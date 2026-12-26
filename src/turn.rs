use futures::future::join_all;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::chat::{Chat, ToolCall};
use crate::client::{Effort, LlmClient, StreamEvent};
use crate::skills::SkillRegistry;
use crate::tool::{ToolRegistry, ToolRun};

pub enum TurnEvent {
    Stream(StreamEvent),
    StreamEnded(Result<(), String>),
    ToolResults(Vec<(ToolCall, String)>),
    SupportedEfforts(Vec<Effort>),
}

pub struct Turn {
    pending: Vec<ToolCall>,
    handle: Option<JoinHandle<()>>,
    epoch: u64,
    tx: UnboundedSender<(u64, TurnEvent)>,
    rx: UnboundedReceiver<(u64, TurnEvent)>,
}

impl Turn {
    pub fn new() -> Self {
        let (tx, rx) = unbounded_channel();
        Self {
            pending: Vec::new(),
            handle: None,
            epoch: 0,
            tx,
            rx,
        }
    }

    fn current(&self, (epoch, event): (u64, TurnEvent)) -> Option<TurnEvent> {
        let live = epoch == self.epoch || matches!(event, TurnEvent::SupportedEfforts(_));
        live.then_some(event)
    }

    pub async fn next_event(&mut self) -> Option<TurnEvent> {
        loop {
            let tagged = self.rx.recv().await?;
            if let Some(event) = self.current(tagged) {
                return Some(event);
            }
        }
    }

    pub fn try_next_event(&mut self) -> Option<TurnEvent> {
        loop {
            let tagged = self.rx.try_recv().ok()?;
            if let Some(event) = self.current(tagged) {
                return Some(event);
            }
        }
    }

    pub fn load_supported_efforts(&self, llm: &LlmClient) {
        let fetch = llm.fetch_supported_efforts();
        let (tx, epoch) = (self.tx.clone(), self.epoch);
        tokio::spawn(async move {
            if let Some(efforts) = fetch.await {
                let _ = tx.send((epoch, TurnEvent::SupportedEfforts(efforts)));
            }
        });
    }

    pub fn start(&mut self, chat: &mut Chat, llm: &LlmClient, tools: &ToolRegistry) {
        chat.begin_turn();
        let (tx, epoch) = (self.tx.clone(), self.epoch);
        let events = tx.clone();
        let response = llm.stream(chat.messages(), tools.specs(), move |event| {
            let _ = events.send((epoch, TurnEvent::Stream(event)));
        });
        self.handle = Some(tokio::spawn(async move {
            let _ = tx.send((epoch, TurnEvent::StreamEnded(response.await)));
        }));
    }

    pub fn cancel(&mut self, chat: &mut Chat) {
        self.pending.clear();
        self.epoch += 1;
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
        chat.end_turn();
    }

    pub fn on_event(
        &mut self,
        event: TurnEvent,
        chat: &mut Chat,
        llm: &mut LlmClient,
        tools: &ToolRegistry,
        skills: &mut SkillRegistry,
    ) {
        match event {
            TurnEvent::Stream(StreamEvent::Delta(text)) => chat.append_delta(&text),
            TurnEvent::Stream(StreamEvent::ReasoningDelta { item_id, text }) => {
                chat.append_thinking(&item_id, &text)
            }
            TurnEvent::Stream(StreamEvent::ToolCall(call)) => self.pending.push(call),
            TurnEvent::StreamEnded(Ok(())) => self.finish(chat, tools, skills),
            TurnEvent::StreamEnded(Err(message)) => {
                self.pending.clear();
                chat.set_error(&message);
            }
            TurnEvent::ToolResults(results) => {
                if chat.is_streaming() {
                    chat.end_turn();
                    for (call, output) in results {
                        chat.record_tool_call(call, output);
                    }
                    self.start(chat, llm, tools);
                }
            }
            TurnEvent::SupportedEfforts(efforts) => llm.set_supported(efforts),
        }
    }

    fn finish(&mut self, chat: &mut Chat, tools: &ToolRegistry, skills: &mut SkillRegistry) {
        if self.pending.is_empty() {
            chat.end_turn();
            return;
        }
        let runs: Vec<(ToolCall, ToolRun)> = std::mem::take(&mut self.pending)
            .into_iter()
            .map(|call| {
                let run = tools.start(&call.name, &call.arguments, skills);
                (call, run)
            })
            .collect();
        let (tx, epoch) = (self.tx.clone(), self.epoch);
        self.handle = Some(tokio::spawn(async move {
            let results = join_all(runs.into_iter().map(|(call, run)| async move {
                (call, run.await)
            }))
            .await;
            let _ = tx.send((epoch, TurnEvent::ToolResults(results)));
        }));
    }
}
