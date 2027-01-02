mod approval;
mod editor;

use std::sync::Arc;

use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinSet;

use crate::builtins::{Detail, Registry, Step, StepFuture};
use crate::chat::{Chat, Outcome, ToolCall, ToolOutput};
use crate::client::{LlmClient, Model, StreamEvent, Usage};
use crate::event::AppEvent;
use crate::skills::SkillRegistry;
pub use approval::Approval;
use approval::Job;
pub use editor::Editor;

pub enum TurnEvent {
    Stream(StreamEvent),
    StreamEnded(Result<(), String>),
    Step(Job, Result<Step, String>),
}

pub struct TaggedEvent {
    pub id: u64,
    pub epoch: u64,
    pub event: TurnEvent,
}

pub struct Turn {
    pub approval: Approval,
    collected: Vec<ToolCall>,
    running: usize,
    tasks: JoinSet<()>,
    epoch: u64,
    id: u64,
    tx: UnboundedSender<AppEvent>,
    tools: Arc<Registry>,
    skills: Arc<SkillRegistry>,
    context_used: Option<u32>,
    totals: Usage,
}

impl Turn {
    pub fn new(
        id: u64,
        tx: UnboundedSender<AppEvent>,
        tools: Arc<Registry>,
        skills: Arc<SkillRegistry>,
    ) -> Self {
        Self {
            approval: Approval::default(),
            collected: Vec::new(),
            running: 0,
            tasks: JoinSet::new(),
            epoch: 0,
            id,
            tx,
            tools,
            skills,
            context_used: None,
            totals: Usage::default(),
        }
    }

    fn sender(&self) -> impl Fn(TurnEvent) + Clone + Send + use<> {
        let tx = self.tx.clone();
        let id = self.id;
        let epoch = self.epoch;
        move |event| {
            let _ = tx.send(AppEvent::Turn(TaggedEvent { id, epoch, event }));
        }
    }

    pub fn context_used(&self) -> Option<u32> {
        self.context_used
    }

    pub fn clear_context_used(&mut self) {
        self.context_used = None;
    }

    pub fn usage(&self) -> Usage {
        self.totals
    }

    pub fn clear_usage(&mut self) {
        self.totals = Usage::default();
        self.context_used = None;
    }

    pub fn awaiting_approval(&self) -> bool {
        self.approval.is_waiting()
    }

    pub fn resolve(
        &mut self,
        answer: Option<String>,
        chat: &mut Chat,
        llm: &LlmClient,
        model: &Model,
    ) {
        if !self.awaiting_approval() {
            return;
        }
        let (job, pending) = self.approval.take();
        match answer {
            Some(answer) => self.run(job, (pending.resume)(answer)),
            None => self.output(job, Outcome::Declined, chat),
        }
        self.settle(chat, llm, model);
    }

    pub fn approve_all(&mut self, chat: &mut Chat, llm: &LlmClient, model: &Model) {
        while self.approval.select_confirm() {
            self.resolve(Some(String::new()), chat, llm, model);
        }
    }

    pub fn decline_all(&mut self, chat: &mut Chat, llm: &LlmClient, model: &Model) {
        while self.awaiting_approval() {
            self.resolve(None, chat, llm, model);
        }
    }

    pub fn start(&mut self, chat: &mut Chat, llm: &LlmClient, model: &Model) {
        self.tasks = JoinSet::new();
        chat.begin_turn();
        let send = self.sender();
        let stream = send.clone();
        let response = llm.stream(
            model,
            chat.messages(),
            self.tools.specs(),
            &chat.tools.instruction(&self.skills),
            move |event| stream(TurnEvent::Stream(event)),
        );
        self.tasks.spawn(async move {
            send(TurnEvent::StreamEnded(response.await));
        });
    }

    fn reset(&mut self) {
        self.approval = Approval::default();
        self.collected.clear();
        self.running = 0;
        self.context_used = None;
    }

    pub fn cancel(&mut self, chat: &mut Chat) {
        self.reset();
        self.epoch += 1;
        self.tasks = JoinSet::new();
        chat.end_turn();
    }

    pub fn on_event(
        &mut self,
        TaggedEvent { epoch, event, .. }: TaggedEvent,
        chat: &mut Chat,
        llm: &LlmClient,
        model: &Model,
    ) {
        if epoch != self.epoch {
            return;
        }
        match event {
            TurnEvent::Stream(StreamEvent::Usage(usage)) => {
                self.context_used = Some(usage.input_tokens);
                self.totals.add(usage);
            }
            TurnEvent::Stream(StreamEvent::Delta(text)) => chat.append_delta(&text),
            TurnEvent::Stream(StreamEvent::ReasoningDelta { item_id, text }) => {
                chat.append_thinking(&item_id, &text)
            }
            TurnEvent::Stream(StreamEvent::ToolCall(mut call)) => {
                call.reason = tools::reason(&call.arguments);
                chat.record_invocation(call.clone());
                self.collected.push(call);
            }
            TurnEvent::StreamEnded(Ok(())) => self.finish(chat),
            TurnEvent::StreamEnded(Err(message)) => {
                self.reset();
                chat.set_error(&message);
            }
            TurnEvent::Step(job, step) => {
                self.running -= 1;
                match step {
                    Ok(Step::Pending(pending)) => {
                        if let Detail::Diff(diff) = &pending.detail {
                            chat.record_diff(&job.call.call_id, diff.clone());
                        }
                        self.approval.push(job, pending);
                    }
                    Ok(Step::Done(output)) => self.output(job, Outcome::Done(output), chat),
                    Err(e) => self.output(job, Outcome::Failed(e), chat),
                }
                self.settle(chat, llm, model);
            }
        }
    }

    fn finish(&mut self, chat: &mut Chat) {
        if self.collected.is_empty() {
            chat.end_turn();
            return;
        }
        for call in std::mem::take(&mut self.collected) {
            let job = Job {
                call,
                comment: None,
            };
            if !chat.tools.allowed(&job.call.name) {
                let message = format!(
                    "tool '{}' is not available in {} mode",
                    job.call.name,
                    chat.tools.label()
                );
                self.run(job, Box::pin(std::future::ready(Err(message))));
                continue;
            }
            let future = self.tools.run(&job.call.name, &job.call.arguments);
            self.run(job, future);
        }
    }

    fn run(&mut self, job: Job, future: StepFuture) {
        let send = self.sender();
        self.running += 1;
        self.tasks.spawn(async move {
            send(TurnEvent::Step(job, future.await));
        });
    }

    fn output(&mut self, job: Job, outcome: Outcome, chat: &mut Chat) {
        chat.record_tool_output(ToolOutput {
            call_id: job.call.call_id,
            name: job.call.name,
            outcome,
            comment: job.comment,
        });
    }

    fn settle(&mut self, chat: &mut Chat, llm: &LlmClient, model: &Model) {
        if self.running > 0 || self.awaiting_approval() {
            return;
        }
        chat.end_turn();
        self.start(chat, llm, model);
    }
}
