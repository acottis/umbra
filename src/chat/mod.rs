mod mode;
pub mod session;

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use tools::{Output, Reason};

use mode::Tools;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    Developer,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub arguments: String,
    pub call_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip)]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

#[derive(Serialize, Deserialize)]
pub enum Outcome {
    Done(Output),
    Failed(String),
    Declined,
}

#[derive(Serialize, Deserialize)]
pub struct ToolOutput {
    pub call_id: String,
    pub name: String,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

impl ToolOutput {
    pub fn is_error(&self) -> bool {
        !matches!(self.outcome, Outcome::Done(_))
    }

    pub fn text(&self) -> Cow<'_, str> {
        let text = match &self.outcome {
            Outcome::Done(output) => output.text(),
            Outcome::Failed(e) => Cow::Owned(format!("error: {e}")),
            Outcome::Declined => Cow::Owned(format!(
                "error: user declined the tool call '{}'",
                self.name
            )),
        };
        match &self.comment {
            Some(comment) => Cow::Owned(format!("{text}\nuser comment: {comment}")),
            None => text,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Thinking {
    pub item_id: String,
    pub text: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Image {
    pub mime: String,
    pub size: usize,
    pub data_url: String,
}

#[derive(Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub text: String,
    pub images: Vec<Image>,
}

#[derive(Serialize, Deserialize)]
pub enum Message {
    Chat(ChatMessage),
    Thinking(Thinking),
    ToolCall(ToolCall),
    ToolOutput(ToolOutput),
    Notice(String),
    Error(String),
}

#[derive(Default)]
pub struct Chat {
    messages: Vec<Message>,
    streaming: bool,
    pub tools: Tools,
}

impl Chat {
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    pub fn is_streaming(&self) -> bool {
        self.streaming
    }

    pub fn begin_turn(&mut self) {
        self.streaming = true;
    }

    pub fn end_turn(&mut self) {
        self.streaming = false;
    }

    pub fn clear(&mut self) {
        self.messages.clear();
        self.streaming = false;
    }

    pub fn truncate(&mut self, len: usize) {
        self.messages.truncate(len);
    }

    pub fn drain_from(&mut self, len: usize) -> Vec<Message> {
        self.messages.drain(len..).collect()
    }

    pub fn extend(&mut self, messages: Vec<Message>) {
        self.messages.extend(messages);
    }

    fn has_streaming_tail(&self) -> bool {
        self.streaming
            && matches!(
                self.messages.last(),
                Some(Message::Chat(m)) if m.role == Role::Assistant
            )
    }

    fn push(&mut self, message: Message) {
        if self.has_streaming_tail() {
            self.messages.insert(self.messages.len() - 1, message);
        } else {
            self.messages.push(message);
        }
    }

    pub fn push_user(&mut self, text: String, images: Vec<Image>) {
        self.push(Message::Chat(ChatMessage {
            role: Role::User,
            text,
            images,
        }));
    }

    pub fn push_developer(&mut self, text: String) {
        self.push(Message::Chat(ChatMessage {
            role: Role::Developer,
            text,
            images: Vec::new(),
        }));
    }

    pub fn notice(&mut self, text: String) {
        self.push(Message::Notice(text));
    }

    pub fn record_invocation(&mut self, call: ToolCall) {
        self.messages.push(Message::ToolCall(call));
    }

    pub fn record_diff(&mut self, call_id: &str, diff: String) {
        for message in &mut self.messages {
            if let Message::ToolCall(call) = message
                && call.call_id == call_id
            {
                call.diff = Some(diff);
                return;
            }
        }
    }

    pub fn record_tool_output(&mut self, output: ToolOutput) {
        let Some(at) = self.messages.iter().position(
            |message| matches!(message, Message::ToolCall(call) if call.call_id == output.call_id),
        ) else {
            self.push(Message::ToolOutput(output));
            return;
        };
        self.messages.insert(at + 1, Message::ToolOutput(output));
    }

    pub fn append_delta(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !matches!(
            self.messages.last(),
            Some(Message::Chat(m)) if m.role == Role::Assistant
        ) {
            self.messages.push(Message::Chat(ChatMessage {
                role: Role::Assistant,
                text: String::new(),
                images: Vec::new(),
            }));
        }
        if let Some(Message::Chat(m)) = self.messages.last_mut() {
            m.text.push_str(text);
        }
    }

    pub fn append_thinking(&mut self, item_id: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        if !matches!(
            self.messages.last(),
            Some(Message::Thinking(t)) if t.item_id == item_id
        ) {
            self.messages.push(Message::Thinking(Thinking {
                item_id: item_id.to_string(),
                text: String::new(),
            }));
        }
        if let Some(Message::Thinking(t)) = self.messages.last_mut() {
            t.text.push_str(text);
        }
    }

    pub fn set_error(&mut self, text: &str) {
        if self.has_streaming_tail() {
            self.messages.pop();
        }
        self.messages.push(Message::Error(text.to_string()));
        self.streaming = false;
    }
}
