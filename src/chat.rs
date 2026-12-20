#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    User,
    Assistant,
    Developer,
}

pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub arguments: String,
}

pub struct ToolOutput {
    pub call_id: String,
    pub name: String,
    pub output: String,
    pub expanded: bool,
}

pub struct Thinking {
    pub item_id: String,
    pub text: String,
    pub expanded: bool,
}

pub struct ChatMessage {
    pub role: Role,
    pub text: String,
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
    pub fn is_streaming_assistant(&self) -> bool {
        matches!(self, Message::Chat(m) if m.role == Role::Assistant && !m.is_error)
    }

    fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            Message::Chat(m) => Some(&mut m.text),
            Message::Thinking(t) => Some(&mut t.text),
            _ => None,
        }
    }
}

pub enum KeyOutcome {
    Continue,
    Quit,
    Cleared,
    ListSkills,
    Skill(String),
    Reasoning(Option<String>),
    Send,
}

#[derive(Default)]
pub struct Chat {
    pub messages: Vec<Message>,
    pub input: String,
    pub cursor: usize,
    pub streaming: bool,
    pub scroll: u16,
    scroll_max: u16,
    follow: bool,
    history: Vec<String>,
    history_index: Option<usize>,
    history_matches: Vec<usize>,
    draft: String,
    pub quit_pending: bool,
}

impl Chat {
    pub fn scroll_up(&mut self, amount: u16) {
        let next = self.scroll.saturating_sub(amount);
        if next < self.scroll {
            self.follow = false;
            self.scroll = next;
        }
    }

    pub fn scroll_down(&mut self, amount: u16) {
        self.scroll = self.scroll.saturating_add(amount);
        if self.scroll >= self.scroll_max {
            self.scroll = self.scroll_max;
            self.follow = true;
        }
    }

    pub fn clamp_scroll(&mut self, total_rows: usize, height: u16) {
        let bottom = total_rows
            .saturating_sub(height as usize)
            .min(u16::MAX as usize) as u16;
        self.scroll_max = bottom;
        if self.follow {
            self.scroll = bottom;
        } else {
            self.scroll = self.scroll.min(bottom);
        }
    }

    fn char_byte_index(&self, char_idx: usize) -> usize {
        self.input
            .char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.input.len())
    }

    pub fn insert_char(&mut self, c: char) {
        self.end_history_mode();
        let byte = self.char_byte_index(self.cursor);
        self.input.insert(byte, c);
        self.cursor += 1;
    }

    pub fn insert_str(&mut self, text: &str) {
        self.end_history_mode();
        let byte = self.char_byte_index(self.cursor);
        let normalized;
        let text = if text.contains('\r') {
            normalized = text
                .chars()
                .map(|c| if c == '\r' { '\n' } else { c })
                .collect::<String>();
            &normalized
        } else {
            text
        };
        self.input.insert_str(byte, text);
        self.cursor += text.chars().count();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        self.end_history_mode();
        let byte = self.char_byte_index(self.cursor);
        let prev = self.input[..byte].chars().next_back().unwrap();
        self.input.remove(byte - prev.len_utf8());
        self.cursor -= 1;
    }

    pub fn delete(&mut self) {
        let byte = self.char_byte_index(self.cursor);
        if byte < self.input.len() {
            self.end_history_mode();
            self.input.remove(byte);
        }
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.input.chars().count());
    }

    pub fn head(&self) -> &str {
        &self.input[..self.char_byte_index(self.cursor)]
    }

    pub fn word_start(&self) -> usize {
        self.head().rfind(char::is_whitespace).map_or(0, |i| i + 1)
    }

    fn tail(&self) -> &str {
        &self.input[self.char_byte_index(self.cursor)..]
    }

    pub fn move_word_left(&mut self) {
        let head = self.head().trim_end();
        let cut = head.rfind(char::is_whitespace).unwrap_or(0);
        self.cursor = head[..cut].trim_end().chars().count();
    }

    pub fn move_word_right(&mut self) {
        let tail = self.tail();
        let trimmed = tail.trim_start();
        let end =
            tail.len() - trimmed.len() + trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
        self.set_cursor_to_byte(self.char_byte_index(self.cursor) + end);
    }

    fn delete_between(&mut self, from: usize, to: usize) {
        let start = self.char_byte_index(from);
        let end = self.char_byte_index(to);
        self.input.replace_range(start..end, "");
        self.cursor = from.min(to);
    }

    fn delete_across(&mut self, move_to: fn(&mut Self)) {
        let before = self.cursor;
        move_to(self);
        self.delete_between(self.cursor, before);
    }

    pub fn delete_word_left(&mut self) {
        self.delete_across(Self::move_word_left);
    }

    pub fn replace_word(&mut self, word_start: usize, replacement: &str) {
        let end = self.char_byte_index(self.cursor);
        self.input.replace_range(word_start..end, replacement);
        self.set_cursor_to_byte(word_start + replacement.len());
    }

    fn set_cursor_to_byte(&mut self, byte: usize) {
        self.cursor = self.input[..byte].chars().count();
    }

    fn move_cursor_to_end(&mut self) {
        self.cursor = self.input.chars().count();
    }

    pub fn line_home(&mut self) {
        let line_start = self.head().rfind('\n').map_or(0, |i| i + 1);
        self.set_cursor_to_byte(line_start);
    }

    pub fn line_end(&mut self) {
        let byte = self.char_byte_index(self.cursor);
        let line_end = self
            .tail()
            .find('\n')
            .map_or(self.input.len(), |i| byte + i);
        self.set_cursor_to_byte(line_end);
    }

    pub fn move_up(&mut self) -> bool {
        let byte = self.char_byte_index(self.cursor);
        let line_start = self.input[..byte].rfind('\n').map_or(0, |i| i + 1);
        if line_start == 0 {
            return false;
        }
        let col = self.input[line_start..byte].chars().count();
        let prev_start = self.input[..line_start - 1].rfind('\n').map_or(0, |i| i + 1);
        let target = self.col_byte(prev_start, &self.input[prev_start..line_start - 1], col);
        self.set_cursor_to_byte(target);
        true
    }

    pub fn move_down(&mut self) -> bool {
        let byte = self.char_byte_index(self.cursor);
        let Some(nl) = self.input[byte..].find('\n') else {
            return false;
        };
        let next_start = byte + nl + 1;
        let line_start = self.input[..byte].rfind('\n').map_or(0, |i| i + 1);
        let col = self.input[line_start..byte].chars().count();
        let next_end = self.input[next_start..]
            .find('\n')
            .map_or(self.input.len(), |i| next_start + i);
        let target = self.col_byte(next_start, &self.input[next_start..next_end], col);
        self.set_cursor_to_byte(target);
        true
    }

    fn col_byte(&self, line_start: usize, content: &str, col: usize) -> usize {
        let col = col.min(content.chars().count());
        line_start + content.chars().take(col).map(|c| c.len_utf8()).sum::<usize>()
    }

    pub fn history_mode(&self) -> bool {
        self.history_index.is_some()
    }

    fn end_history_mode(&mut self) {
        self.history_index = None;
        self.history_matches.clear();
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        match self.history_index {
            Some(i) => self.history_index = Some(i.saturating_sub(1)),
            None => {
                self.draft = self.input.clone();
                let needle = self.head().to_lowercase();
                self.history_matches = self
                    .history
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| entry.to_lowercase().starts_with(&needle))
                    .map(|(i, _)| i)
                    .collect();
                if self.history_matches.is_empty() {
                    return;
                }
                self.history_index = Some(self.history_matches.len() - 1);
            }
        }
        let i = self.history_index.unwrap();
        self.input = self.history[self.history_matches[i]].clone();
        self.move_cursor_to_end();
    }

    pub fn cancel_history(&mut self) {
        self.input = std::mem::take(&mut self.draft);
        self.end_history_mode();
        self.move_cursor_to_end();
    }

    pub fn history_next(&mut self) {
        let Some(i) = self.history_index else { return };
        if i + 1 < self.history_matches.len() {
            self.history_index = Some(i + 1);
            self.input = self.history[self.history_matches[i + 1]].clone();
        } else {
            self.end_history_mode();
            self.input = std::mem::take(&mut self.draft);
        }
        self.move_cursor_to_end();
    }

    pub fn reset_input(&mut self) {
        self.input.clear();
        self.cursor = 0;
    }

    fn streaming_tail(&self) -> Option<&Message> {
        self.streaming
            .then(|| self.messages.last())?
            .filter(|m| m.is_streaming_assistant())
    }

    fn record_history(&mut self, text: &str) {
        if self.history.last().map(String::as_str) != Some(text) {
            self.history.push(text.to_string());
        }
        self.end_history_mode();
        self.draft.clear();
    }

    pub fn send(&mut self) -> KeyOutcome {
        let text = self.input.trim().to_string();
        let command = parse_command(&text);
        if text.is_empty() || (self.streaming && command.is_none()) {
            return KeyOutcome::Continue;
        }
        self.record_history(&text);
        if let Some(command) = command {
            return self.apply_command(command);
        }
        self.messages
            .push(Message::Chat(ChatMessage {
                role: Role::User,
                text,
                is_error: false,
            }));
        self.start_turn();
        KeyOutcome::Send
    }

    pub fn start_turn(&mut self) {
        self.streaming = true;
        self.reset_input();
        self.scroll = 0;
        self.follow = true;
    }

    fn extend_tail(
        &mut self,
        text: &str,
        tail: impl Fn(&Message) -> bool,
        fresh: impl Fn() -> Message,
    ) {
        if !self.streaming || text.is_empty() {
            return;
        }
        if !self.messages.last().is_some_and(tail) {
            self.messages.push(fresh());
            self.scroll = 0;
            self.follow = true;
        }
        if let Some(slot) = self.messages.last_mut().and_then(|m| m.text_mut()) {
            slot.push_str(text);
        }
    }

    pub fn append_thinking(&mut self, item_id: &str, text: &str) {
        self.extend_tail(
            text,
            |m| matches!(m, Message::Thinking(t) if t.item_id == item_id),
            move || {
                Message::Thinking(Thinking {
                    item_id: item_id.to_string(),
                    text: String::new(),
                    expanded: false,
                })
            },
        );
    }

    fn apply_command(&mut self, command: Command) -> KeyOutcome {
        match command {
            Command::Quit => KeyOutcome::Quit,
            Command::Clear => {
                self.messages.clear();
                self.scroll = 0;
                self.scroll_max = 0;
                self.follow = true;
                self.reset_input();
                KeyOutcome::Cleared
            }
            Command::ListSkills => {
                self.reset_input();
                KeyOutcome::ListSkills
            }
            Command::ActivateSkill(name) => {
                self.reset_input();
                match name {
                    Some(name) => KeyOutcome::Skill(name),
                    None => {
                        self.push(Message::Notice("usage: /skill <name>".to_string()));
                        KeyOutcome::Continue
                    }
                }
            }
            Command::Reasoning(name) => {
                self.reset_input();
                KeyOutcome::Reasoning(name)
            }
        }
    }

    pub fn push_message(&mut self, role: Role, text: String) {
        self.push(Message::Chat(ChatMessage {
            role,
            text,
            is_error: false,
        }));
    }

    pub fn record_tool_call(&mut self, call: ToolCall, output: String) {
        self.push(Message::ToolCall(ToolCall {
            call_id: call.call_id.clone(),
            name: call.name.clone(),
            arguments: call.arguments,
        }));
        self.push(Message::ToolOutput(ToolOutput {
            call_id: call.call_id,
            name: call.name,
            output,
            expanded: false,
        }));
    }

    pub fn toggle_expanded(&mut self, index: usize) {
        match self.messages.get_mut(index) {
            Some(Message::ToolOutput(out)) => out.expanded = !out.expanded,
            Some(Message::Thinking(t)) => t.expanded = !t.expanded,
            _ => {}
        }
    }

    pub fn push(&mut self, message: Message) {
        if self.streaming_tail().is_some() {
            self.messages.insert(self.messages.len() - 1, message);
        } else {
            self.messages.push(message);
        }
        self.scroll = 0;
        self.follow = true;
    }

    pub fn append_delta(&mut self, text: &str) {
        self.extend_tail(text, Message::is_streaming_assistant, || {
            Message::Chat(ChatMessage {
                role: Role::Assistant,
                text: String::new(),
                is_error: false,
            })
        });
    }

    pub fn set_error(&mut self, text: &str) {
        if !self.streaming {
            return;
        }
        let message = format!("error: {text}");
        if let Some(Message::Chat(last)) = self
            .messages
            .last_mut()
            .filter(|m| m.is_streaming_assistant())
        {
            last.text = message;
            last.is_error = true;
        } else {
            self.push(Message::Chat(ChatMessage {
                role: Role::Assistant,
                text: message,
                is_error: true,
            }));
        }
        self.streaming = false;
    }
}

enum Command {
    Quit,
    Clear,
    ListSkills,
    ActivateSkill(Option<String>),
    Reasoning(Option<String>),
}

fn parse_command(text: &str) -> Option<Command> {
    let mut args = text.split_whitespace();
    match args.next()? {
        "/quit" => Some(Command::Quit),
        "/new" | "/clear" => Some(Command::Clear),
        "/skills" => Some(Command::ListSkills),
        "/skill" => Some(Command::ActivateSkill(args.next().map(String::from))),
        "/reasoning" => Some(Command::Reasoning(args.next().map(String::from))),
        _ => None,
    }
}

pub enum CompletionSource {
    Skills,
    Efforts,
}

pub const COMMANDS: [(&str, &[CompletionSource]); 6] = [
    ("/quit", &[]),
    ("/new", &[]),
    ("/clear", &[]),
    ("/skills", &[]),
    ("/skill", &[CompletionSource::Skills]),
    ("/reasoning", &[CompletionSource::Efforts]),
];

pub fn command_sources(name: &str) -> &'static [CompletionSource] {
    COMMANDS
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map_or(&[], |(_, sources)| *sources)
}

