pub use async_openai::types::responses::{FunctionToolCall as ToolCall, Role};

pub struct ToolOutput {
    pub call_id: String,
    pub name: String,
    pub output: String,
}

pub struct Thinking {
    pub item_id: String,
    pub text: String,
}

#[derive(Clone)]
pub struct Image {
    pub mime: String,
    pub data: Vec<u8>,
    pub data_url: String,
}

pub struct ChatMessage {
    pub role: Role,
    pub text: String,
    pub images: Vec<Image>,
    pub is_error: bool,
}

pub enum Message {
    Chat(ChatMessage),
    Thinking(Thinking),
    ToolCall(ToolCall),
    ToolOutput(ToolOutput),
    Notice(String),
}

impl Message {
    fn chat(role: Role, text: String, images: Vec<Image>, is_error: bool) -> Self {
        Message::Chat(ChatMessage {
            role,
            text,
            images,
            is_error,
        })
    }

    fn is_streaming_assistant(&self) -> bool {
        matches!(self, Message::Chat(m) if m.role == Role::Assistant && !m.is_error)
    }
}

#[derive(Default)]
pub struct Chat {
    messages: Vec<Message>,
    streaming: bool,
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
            && self
                .messages
                .last()
                .is_some_and(Message::is_streaming_assistant)
    }

    fn push(&mut self, message: Message) {
        let at = self.messages.len() - self.has_streaming_tail() as usize;
        self.messages.insert(at, message);
    }

    pub fn push_message(&mut self, role: Role, text: String, images: Vec<Image>) {
        self.push(Message::chat(role, text, images, false));
    }

    pub fn notice(&mut self, text: String) {
        self.push(Message::Notice(text));
    }

    pub fn record_tool_call(&mut self, call: ToolCall, output: String) {
        let output = ToolOutput {
            call_id: call.call_id.clone(),
            name: call.name.clone(),
            output,
        };
        self.push(Message::ToolCall(call));
        self.push(Message::ToolOutput(output));
    }

    fn extend_tail(
        &mut self,
        delta: &str,
        tail: impl Fn(&Message) -> bool,
        fresh: impl Fn() -> Message,
    ) {
        if !self.streaming || delta.is_empty() {
            return;
        }
        if !self.messages.last().is_some_and(tail) {
            self.messages.push(fresh());
        }
        match self.messages.last_mut() {
            Some(Message::Chat(m)) => m.text.push_str(delta),
            Some(Message::Thinking(t)) => t.text.push_str(delta),
            _ => {}
        }
    }

    pub fn append_delta(&mut self, text: &str) {
        self.extend_tail(text, Message::is_streaming_assistant, || {
            Message::chat(Role::Assistant, String::new(), Vec::new(), false)
        });
    }

    pub fn append_thinking(&mut self, item_id: &str, text: &str) {
        self.extend_tail(
            text,
            |m| matches!(m, Message::Thinking(t) if t.item_id == item_id),
            || {
                Message::Thinking(Thinking {
                    item_id: item_id.to_string(),
                    text: String::new(),
                })
            },
        );
    }

    pub fn set_error(&mut self, text: &str) {
        if !self.streaming {
            return;
        }
        if self.has_streaming_tail() {
            self.messages.pop();
        }
        self.messages.push(Message::chat(
            Role::Assistant,
            format!("error: {text}"),
            Vec::new(),
            true,
        ));
        self.streaming = false;
    }
}
