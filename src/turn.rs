use futures::future::join_all;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

use crate::chat::{Chat, ToolCall};
use crate::client::{Effort, LlmClient, StreamEvent};
use crate::skills::Skills;
use crate::tool::{ToolRegistry, ToolRun};

pub enum TurnEvent {
    Stream(StreamEvent),
    StreamEnded(Result<(), String>),
    ToolResults(Vec<(ToolCall, String)>),
    SupportedEfforts(Vec<Effort>),
}

pub struct TaggedEvent {
    pub id: u64,
    pub epoch: u64,
    pub event: TurnEvent,
}

pub struct Turn {
    pending: Vec<ToolCall>,
    handle: Option<JoinHandle<()>>,
    epoch: u64,
    id: u64,
    tx: UnboundedSender<TaggedEvent>,
}

impl Turn {
    pub fn new(id: u64, tx: UnboundedSender<TaggedEvent>) -> Self {
        Self {
            pending: Vec::new(),
            handle: None,
            epoch: 0,
            id,
            tx,
        }
    }

    pub fn load_supported_efforts(&self, llm: &LlmClient) {
        let fetch = llm.fetch_supported_efforts();
        let (tx, id, epoch) = (self.tx.clone(), self.id, self.epoch);
        tokio::spawn(async move {
            if let Some(efforts) = fetch.await {
                let _ = tx.send(TaggedEvent {
                    id,
                    epoch,
                    event: TurnEvent::SupportedEfforts(efforts),
                });
            }
        });
    }

    pub fn start(&mut self, chat: &mut Chat, llm: &LlmClient, tools: &ToolRegistry) {
        chat.begin_turn();
        let (tx, id, epoch) = (self.tx.clone(), self.id, self.epoch);
        let events = tx.clone();
        let response = llm.stream(chat.messages(), tools.specs(), move |event| {
            let _ = events.send(TaggedEvent {
                id,
                epoch,
                event: TurnEvent::Stream(event),
            });
        });
        self.handle = Some(tokio::spawn(async move {
            let _ = tx.send(TaggedEvent {
                id,
                epoch,
                event: TurnEvent::StreamEnded(response.await),
            });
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
        TaggedEvent { epoch, event, .. }: TaggedEvent,
        chat: &mut Chat,
        llm: &mut LlmClient,
        tools: &ToolRegistry,
        skills: &mut Skills,
    ) {
        if epoch != self.epoch && !matches!(event, TurnEvent::SupportedEfforts(_)) {
            return;
        }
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

    fn finish(&mut self, chat: &mut Chat, tools: &ToolRegistry, skills: &mut Skills) {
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
        let (tx, id, epoch) = (self.tx.clone(), self.id, self.epoch);
        self.handle = Some(tokio::spawn(async move {
            let results = join_all(
                runs.into_iter()
                    .map(|(call, run)| async move { (call, run.await) }),
            )
            .await;
            let _ = tx.send(TaggedEvent {
                id,
                epoch,
                event: TurnEvent::ToolResults(results),
            });
        }));
    }
}
