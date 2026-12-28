use futures::future::join_all;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

use crate::chat::{Chat, ToolCall};
use crate::client::{Effort, LlmClient, StreamEvent};
use tools::{ToolError, ToolRegistry, ToolResult};

pub enum TurnEvent {
    Stream(StreamEvent),
    StreamEnded(Result<(), String>),
    ToolResults(Vec<(ToolCall, Result<ToolResult, ToolError>)>),
    SupportedEfforts(Vec<Effort>),
    ContextWindow(u32),
}

pub struct TaggedEvent {
    pub id: u64,
    pub epoch: u64,
    pub event: TurnEvent,
}

pub struct Turn {
    pending: Vec<ToolCall>,
    awaiting_approval: bool,
    handle: Option<JoinHandle<()>>,
    epoch: u64,
    id: u64,
    tx: UnboundedSender<TaggedEvent>,
    context_used: Option<u32>,
}

impl Turn {
    pub fn new(id: u64, tx: UnboundedSender<TaggedEvent>) -> Self {
        Self {
            pending: Vec::new(),
            awaiting_approval: false,
            handle: None,
            epoch: 0,
            id,
            tx,
            context_used: None,
        }
    }

    pub fn context_used(&self) -> Option<u32> {
        self.context_used
    }

    pub fn clear_context_used(&mut self) {
        self.context_used = None;
    }

    pub fn approval_pending(&self) -> &[ToolCall] {
        if self.awaiting_approval {
            &self.pending
        } else {
            &[]
        }
    }

    pub fn approve(&mut self, tools: &ToolRegistry) {
        self.awaiting_approval = false;
        self.run_pending(tools);
    }

    pub fn deny(&mut self, chat: &mut Chat, llm: &LlmClient, tools: &ToolRegistry) {
        self.awaiting_approval = false;
        chat.end_turn();
        for call in std::mem::take(&mut self.pending) {
            let output = Err(ToolError::Declined(call.name.clone()));
            chat.record_tool_call(call, output);
        }
        self.start(chat, llm, tools);
    }

    pub fn load_model_info(&self, llm: &LlmClient) {
        let fetch = llm.fetch_model_info();
        let (tx, id, epoch) = (self.tx.clone(), self.id, self.epoch);
        tokio::spawn(async move {
            let (efforts, context_window) = fetch.await;
            if let Some(efforts) = efforts {
                let _ = tx.send(TaggedEvent {
                    id,
                    epoch,
                    event: TurnEvent::SupportedEfforts(efforts),
                });
            }
            if let Some(window) = context_window {
                let _ = tx.send(TaggedEvent {
                    id,
                    epoch,
                    event: TurnEvent::ContextWindow(window),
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
        self.awaiting_approval = false;
        self.context_used = None;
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
    ) {
        if epoch != self.epoch
            && !matches!(
                event,
                TurnEvent::SupportedEfforts(_) | TurnEvent::ContextWindow(_)
            )
        {
            return;
        }
        match event {
            TurnEvent::Stream(StreamEvent::Usage(tokens)) => self.context_used = Some(tokens),
            TurnEvent::Stream(StreamEvent::Delta(text)) => chat.append_delta(&text),
            TurnEvent::Stream(StreamEvent::ReasoningDelta { item_id, text }) => {
                chat.append_thinking(&item_id, &text)
            }
            TurnEvent::Stream(StreamEvent::ToolCall(call)) => self.pending.push(call),
            TurnEvent::StreamEnded(Ok(())) => self.finish(chat, tools),
            TurnEvent::StreamEnded(Err(message)) => {
                self.pending.clear();
                self.context_used = None;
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
            TurnEvent::ContextWindow(window) => llm.set_context_window(window),
        }
    }

    fn finish(&mut self, chat: &mut Chat, tools: &ToolRegistry) {
        if self.pending.is_empty() {
            chat.end_turn();
            return;
        }
        if self
            .pending
            .iter()
            .any(|call| tools.requires_approval(&call.name))
        {
            self.awaiting_approval = true;
            return;
        }
        self.run_pending(tools);
    }

    fn run_pending(&mut self, tools: &ToolRegistry) {
        let runs: Vec<(ToolCall, _)> = std::mem::take(&mut self.pending)
            .into_iter()
            .map(|call| {
                let run = tools.start(&call.name, &call.arguments);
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
