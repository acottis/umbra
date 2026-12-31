mod comment;

use futures_util::future::join_all;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

use crate::chat::{Chat, Outcome, ToolCall, ToolOutput};
use crate::client::{LlmClient, Model, StreamEvent};
use crate::event::AppEvent;
pub use comment::Comment;
use tools::ToolRegistry;

pub enum TurnEvent {
    Stream(StreamEvent),
    StreamEnded(Result<(), String>),
    ToolResults(Vec<ToolOutput>),
}

pub struct TaggedEvent {
    pub id: u64,
    pub epoch: u64,
    pub event: TurnEvent,
}

#[derive(Clone)]
struct TurnHandle {
    tx: UnboundedSender<AppEvent>,
    id: u64,
    epoch: u64,
}

impl TurnHandle {
    fn send(&self, event: TurnEvent) {
        let _ = self.tx.send(AppEvent::Turn(TaggedEvent {
            id: self.id,
            epoch: self.epoch,
            event,
        }));
    }
}

struct DecidedToolCall {
    call: ToolCall,
    approved: bool,
    comment: Option<String>,
}

impl DecidedToolCall {
    fn new(call: ToolCall, approved: bool, comment: Option<String>) -> Self {
        Self {
            call,
            approved,
            comment,
        }
    }

    fn approved(call: ToolCall) -> Self {
        Self::new(call, true, None)
    }

    fn run(self, tools: &ToolRegistry) -> impl Future<Output = ToolOutput> + use<> {
        let Self {
            call,
            approved,
            comment,
        } = self;
        let run = approved.then(|| tools.start(&call.name, &call.arguments));
        async move {
            let outcome = match run {
                Some(run) => run.await.map_or_else(Outcome::Failed, Outcome::Done),
                None => Outcome::Declined,
            };
            ToolOutput {
                call_id: call.call_id,
                name: call.name,
                outcome,
                comment,
            }
        }
    }
}

pub struct Turn {
    pending: Vec<ToolCall>,
    decided: Vec<DecidedToolCall>,
    selected: usize,
    pub comment: Comment,
    collected: Vec<ToolCall>,
    handle: Option<JoinHandle<()>>,
    epoch: u64,
    id: u64,
    tx: UnboundedSender<AppEvent>,
    context_used: Option<u32>,
}

impl Turn {
    pub fn new(id: u64, tx: UnboundedSender<AppEvent>) -> Self {
        Self {
            pending: Vec::new(),
            decided: Vec::new(),
            selected: 0,
            comment: Comment::default(),
            collected: Vec::new(),
            handle: None,
            epoch: 0,
            id,
            tx,
            context_used: None,
        }
    }

    fn handle(&self) -> TurnHandle {
        TurnHandle {
            tx: self.tx.clone(),
            id: self.id,
            epoch: self.epoch,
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
        let comment = self.comment.take();
        self.decided
            .push(DecidedToolCall::new(call, approved, comment));
        self.selected = self.selected.min(self.pending.len().saturating_sub(1));
        if self.pending.is_empty() {
            self.run_decided(tools);
        }
    }

    pub fn decide_all(&mut self, approved: bool, tools: &ToolRegistry) {
        if !self.awaiting_approval() {
            return;
        }
        let mut comment = self.comment.take();
        self.decided.extend(
            self.pending
                .drain(..)
                .map(|call| DecidedToolCall::new(call, approved, comment.take())),
        );
        self.run_decided(tools);
    }

    pub fn start(&mut self, chat: &mut Chat, llm: &LlmClient, model: &Model, tools: &ToolRegistry) {
        chat.begin_turn();
        let handle = self.handle();
        let stream = handle.clone();
        let response = llm.stream(
            model,
            chat.messages(),
            chat.tools.specs(tools),
            &chat.tools.instruction(),
            move |event| {
                stream.send(TurnEvent::Stream(event));
            },
        );
        self.handle = Some(tokio::spawn(async move {
            handle.send(TurnEvent::StreamEnded(response.await));
        }));
    }

    fn reset(&mut self) {
        self.pending.clear();
        self.decided.clear();
        self.selected = 0;
        self.comment = Comment::default();
        self.collected.clear();
        self.context_used = None;
    }

    pub fn cancel(&mut self, chat: &mut Chat) {
        self.reset();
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
        llm: &LlmClient,
        model: &Model,
        tools: &ToolRegistry,
    ) {
        if epoch != self.epoch {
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
                self.reset();
                chat.set_error(&message);
            }
            TurnEvent::ToolResults(results) => {
                if chat.is_streaming() {
                    chat.end_turn();
                    for output in results {
                        chat.record_tool_output(output);
                    }
                    self.start(chat, llm, model, tools);
                }
            }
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
        let runs: Vec<_> = self
            .decided
            .drain(..)
            .map(|decided| decided.run(tools))
            .collect();
        let handle = self.handle();
        self.handle = Some(tokio::spawn(async move {
            handle.send(TurnEvent::ToolResults(join_all(runs).await));
        }));
    }
}
