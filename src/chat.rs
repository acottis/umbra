use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use tools::{ToolError, ToolRegistry, ToolResult, ToolSpec};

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
}

#[derive(Serialize, Deserialize)]
pub struct ToolOutput {
    pub call_id: String,
    pub name: String,
    pub output: Result<ToolResult, ToolError>,
}

impl ToolOutput {
    pub fn text(&self) -> Cow<'_, str> {
        match &self.output {
            Ok(result) => Cow::Borrowed(&result.text),
            Err(e) => Cow::Owned(format!("error: {e}")),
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

pub struct Tools {
    enabled: bool,
}

impl Default for Tools {
    fn default() -> Self {
        Self { enabled: false }
    }
}

impl Tools {
    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
    }

    pub fn label(&self) -> &'static str {
        if self.enabled { "agent" } else { "ask" }
    }

    pub fn specs<'a>(&self, registry: &'a ToolRegistry) -> &'a [ToolSpec] {
        if self.enabled { registry.specs() } else { &[] }
    }

    pub fn instruction(&self) -> String {
        let tools = if self.enabled {
            "Tools are available.\nOnly use the `shell_command` tool if other tools cannot complete the task."
        } else {
            "Tools have been disabled, check the active tool list before trying to call any."
        };
        match std::env::current_dir() {
            Ok(dir) => format!("{tools}\nCurrent working directory: {}", dir.display()),
            Err(_) => tools.to_string(),
        }
    }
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

    pub fn record_tool_output(&mut self, call: ToolCall, output: Result<ToolResult, ToolError>) {
        self.push(Message::ToolOutput(ToolOutput {
            call_id: call.call_id,
            name: call.name,
            output,
        }));
    }

    pub fn append_delta(&mut self, text: &str) {
        if !self.streaming || text.is_empty() {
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
        if !self.streaming || text.is_empty() {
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
        if !self.streaming {
            return;
        }
        if self.has_streaming_tail() {
            self.messages.pop();
        }
        self.messages.push(Message::Error(text.to_string()));
        self.streaming = false;
    }
}
