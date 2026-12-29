use futures::future::join_all;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::chat::{Chat, ToolCall};
use crate::client::{Effort, LlmClient, StreamEvent};
use tools::{ToolError, ToolFuture, ToolRegistry, ToolResult};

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

pub struct TurnEvents {
    tx: UnboundedSender<TaggedEvent>,
    rx: UnboundedReceiver<TaggedEvent>,
}

impl TurnEvents {
    pub fn new() -> Self {
        let (tx, rx) = unbounded_channel();
        Self { tx, rx }
    }

    pub fn sender(&self) -> UnboundedSender<TaggedEvent> {
        self.tx.clone()
    }

    pub async fn recv(&mut self) -> Option<TaggedEvent> {
        self.rx.recv().await
    }

    pub fn try_recv(&mut self) -> Option<TaggedEvent> {
        self.rx.try_recv().ok()
    }
}

struct DecidedToolCall {
    call: ToolCall,
    approved: bool,
}

impl DecidedToolCall {
    fn new(call: ToolCall, approved: bool) -> Self {
        Self { call, approved }
    }

    fn approved(call: ToolCall) -> Self {
        Self::new(call, true)
    }

    fn declined(call: ToolCall) -> Self {
        Self::new(call, false)
    }
}

pub struct Turn {
    pending: Vec<ToolCall>,
    decided: Vec<DecidedToolCall>,
    selected: usize,
    collected: Vec<ToolCall>,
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
            decided: Vec::new(),
            selected: 0,
            collected: Vec::new(),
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

    pub fn awaiting_approval(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn approval_pending(&self) -> &[ToolCall] {
        &self.pending
    }

    pub fn approval_selected(&self) -> usize {
        self.selected.min(self.pending.len().saturating_sub(1))
    }

    pub fn select_up(&mut self) {
        if self.awaiting_approval() {
            self.selected = self.selected.saturating_sub(1);
        }
    }

    pub fn select_down(&mut self) {
        if self.awaiting_approval() {
            self.selected = (self.selected + 1).min(self.pending.len().saturating_sub(1));
        }
    }

    pub fn decide(&mut self, approved: bool, tools: &ToolRegistry) {
        if !self.awaiting_approval() {
            return;
        }
        let call = self.pending.remove(self.selected);
        self.decided.push(DecidedToolCall::new(call, approved));
        self.selected = self.selected.min(self.pending.len().saturating_sub(1));
        if self.pending.is_empty() {
            self.run_decided(tools);
        }
    }

    pub fn approve_all(&mut self, tools: &ToolRegistry) {
        if !self.awaiting_approval() {
            return;
        }
        self.decided
            .extend(self.pending.drain(..).map(DecidedToolCall::approved));
        self.run_decided(tools);
    }

    pub fn deny_all(&mut self, tools: &ToolRegistry) {
        if !self.awaiting_approval() {
            return;
        }
        self.decided
            .extend(self.pending.drain(..).map(DecidedToolCall::declined));
        self.run_decided(tools);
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
        self.decided.clear();
        self.selected = 0;
        self.collected.clear();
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
            TurnEvent::Stream(StreamEvent::ToolCall(call)) => {
                chat.record_invocation(call.clone());
                self.collected.push(call);
            }
            TurnEvent::StreamEnded(Ok(())) => self.finish(chat, tools),
            TurnEvent::StreamEnded(Err(message)) => {
                self.pending.clear();
                self.decided.clear();
                self.selected = 0;
                self.collected.clear();
                self.context_used = None;
                chat.set_error(&message);
            }
            TurnEvent::ToolResults(results) => {
                if chat.is_streaming() {
                    chat.end_turn();
                    for (call, output) in results {
                        chat.record_tool_output(call, output);
                    }
                    self.start(chat, llm, tools);
                }
            }
            TurnEvent::SupportedEfforts(efforts) => llm.set_supported(efforts),
            TurnEvent::ContextWindow(window) => llm.set_context_window(window),
        }
    }

    fn finish(&mut self, chat: &mut Chat, tools: &ToolRegistry) {
        if self.collected.is_empty() {
            chat.end_turn();
            return;
        }
        let (gated, auto): (Vec<_>, Vec<_>) = std::mem::take(&mut self.collected)
            .into_iter()
            .partition(|call| tools.requires_approval(&call.name));
        self.decided = auto.into_iter().map(DecidedToolCall::approved).collect();
        self.pending = gated;
        self.selected = 0;
        if self.pending.is_empty() {
            self.run_decided(tools);
        }
    }

    fn run_decided(&mut self, tools: &ToolRegistry) {
        let runs: Vec<(ToolCall, _)> = std::mem::take(&mut self.decided)
            .into_iter()
            .map(|DecidedToolCall { call, approved }| {
                let run: ToolFuture = if approved {
                    tools.start(&call.name, &call.arguments)
                } else {
                    Box::pin(std::future::ready(Err(ToolError::Declined(
                        call.name.clone(),
                    ))))
                };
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
