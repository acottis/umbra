mod clipboard;
pub mod command;
mod completion;
mod input;

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::builtins::Registry;
use crate::chat::session::{self, Session};
use crate::chat::{Chat, Image, Message, Role};
use crate::client::{LlmClient, Model};
use crate::event::AppEvent;
use crate::skills::SkillRegistry;
use crate::turn::Turn;
use crate::ui::{ConversationView, InputBoxState};
use command::Command;
use completion::Completer;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use input::InputEditor;
use tokio::sync::mpsc::UnboundedSender;

#[cfg(windows)]
const SHELL: &[&str] = &["powershell", "-NoProfile", "-NonInteractive", "-Command"];
#[cfg(not(windows))]
const SHELL: &[&str] = &["sh", "-c"];

pub struct Tab {
    pub id: u64,
    pub chat: Chat,
    pub input: InputEditor,
    pub input_state: InputBoxState,
    pub view: ConversationView,
    pub completer: Completer,
    pub turn: Turn,
    pub model: Model,
    pub pending_images: Vec<Image>,
    pub rewind: Option<usize>,
    live_draft: Option<(String, Vec<Image>)>,
    undone: Option<(usize, Vec<Message>)>,
    pub skills: Arc<SkillRegistry>,
    active_skills: BTreeSet<String>,
    session_name: Option<String>,
}

impl Tab {
    pub fn new(
        id: u64,
        tx: UnboundedSender<AppEvent>,
        registry: Arc<SkillRegistry>,
        model: Model,
        tools: Arc<Registry>,
    ) -> Tab {
        Tab {
            id,
            chat: Chat::default(),
            input: InputEditor::default(),
            input_state: InputBoxState::default(),
            view: ConversationView::default(),
            completer: Completer::default(),
            turn: Turn::new(id, tx, tools, Arc::clone(&registry)),
            model,
            pending_images: Vec::new(),
            rewind: None,
            live_draft: None,
            undone: None,
            skills: registry,
            active_skills: BTreeSet::new(),
            session_name: None,
        }
    }

    pub fn title(&self) -> String {
        for message in self.chat.messages() {
            if let Message::Chat(m) = message
                && m.role == Role::User
            {
                let first = m.text.lines().next().unwrap_or("").trim();
                if !first.is_empty() {
                    return first.chars().take(28).collect();
                }
            }
        }
        "New chat".to_string()
    }

    pub fn cancel(&mut self) {
        self.turn.cancel(&mut self.chat);
    }

    pub fn toggle_mode(&mut self) {
        self.chat.tools.toggle();
    }

    pub fn discard_draft(&mut self) -> bool {
        self.view.clear_selection();
        if self.input.is_empty() && self.pending_images.is_empty() {
            return false;
        }
        self.input.clear();
        self.pending_images.clear();
        self.rewind = None;
        self.live_draft = None;
        true
    }

    pub fn on_key(&mut self, key: KeyEvent, llm: &LlmClient) -> Option<Command> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        if self.turn.awaiting_approval() {
            let editing = self.turn.approval.editor.editing();
            let (chat, model) = (&mut self.chat, &self.model);
            if let Some(answer) = self.turn.approval.on_key(key) {
                self.turn.resolve(Some(answer), chat, llm, model);
                return None;
            }
            if editing {
                return None;
            }
            match key.code {
                KeyCode::Char('n') => self.turn.resolve(None, chat, llm, model),
                KeyCode::Char('a') => self.turn.approve_all(chat, llm, model),
                KeyCode::Esc => self.turn.decline_all(chat, llm, model),
                KeyCode::Up => self.turn.approval.select_up(),
                KeyCode::Down => self.turn.approval.select_down(),
                KeyCode::BackTab => self.toggle_mode(),
                KeyCode::PageUp => self.view.page_up(),
                KeyCode::PageDown => self.view.page_down(),
                _ => {}
            }
            return None;
        }
        let streaming = self.chat.is_streaming();
        if self.view.on_selection_key(key, streaming) {
            return None;
        }
        match key.code {
            KeyCode::Esc if streaming => self.cancel(),
            KeyCode::Esc if self.input.history_mode() => self.input.cancel_history(),
            KeyCode::Esc if self.rewind.is_some() => self.cancel_rewind(),
            KeyCode::Esc => self.completer.dismiss(self.input.head()),
            KeyCode::Enter if alt || ctrl || shift => self.input.insert_char('\n'),
            KeyCode::Enter => {
                if !self.completer.accept(&mut self.input) {
                    return self.submit(llm);
                }
            }
            KeyCode::Up if alt => self.rewind_step(true),
            KeyCode::Down if alt => self.rewind_step(false),
            KeyCode::Up | KeyCode::Down => {
                let up = key.code == KeyCode::Up;
                if self.completer.current().is_some() {
                    self.completer.cycle(if up { -1 } else { 1 });
                } else if up {
                    if !self.input.move_up() {
                        self.input.history_prev();
                    }
                } else if !self.input.move_down() {
                    self.input.history_next();
                }
            }
            KeyCode::Backspace => {
                if self.input.text().is_empty() {
                    self.pending_images.pop();
                } else {
                    self.input.backspace();
                }
            }
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left if ctrl || alt => self.input.move_word_left(),
            KeyCode::Right if ctrl || alt => self.input.move_word_right(),
            KeyCode::Left => self.input.move_left(),
            KeyCode::Right => self.input.move_right(),
            KeyCode::Home => self.input.line_home(),
            KeyCode::End => self.input.line_end(),
            KeyCode::BackTab => self.toggle_mode(),
            KeyCode::Tab => {
                self.completer.accept(&mut self.input);
            }
            KeyCode::Char('z') if ctrl => self.undo_rewind(),
            KeyCode::Char('w') if ctrl => self.input.delete_word_left(),
            KeyCode::Char('v') | KeyCode::Char('p') if ctrl => self.paste_image(),
            KeyCode::PageUp => self.view.page_up(),
            KeyCode::PageDown => self.view.page_down(),
            KeyCode::Char(c)
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
            {
                self.input.insert_char(c);
            }
            _ => {}
        }
        None
    }

    pub fn clear(&mut self) {
        self.cancel();
        self.turn.clear_usage();
        self.chat.clear();
        self.pending_images.clear();
        self.rewind = None;
        self.live_draft = None;
        self.undone = None;
        self.view = ConversationView::default();
        self.active_skills.clear();
        self.session_name = None;
    }

    pub fn list_skills(&mut self) {
        if self.skills.has_skills() {
            self.chat.push_developer(self.skills.listing());
        } else {
            self.chat.notice(self.skills.empty_listing());
        }
        for diagnostic in self.skills.diagnostics() {
            self.chat.notice(diagnostic.clone());
        }
    }

    pub fn activate_skill(&mut self, name: &str) {
        match self.skills.activate(name, &mut self.active_skills) {
            Ok(content) => self.chat.push_developer(content),
            Err(e) => self.chat.notice(e.to_string()),
        }
    }

    pub fn run_shell(&mut self, command: String, send: bool) {
        let output = std::process::Command::new(SHELL[0])
            .args(&SHELL[1..])
            .arg(&command)
            .stdin(std::process::Stdio::null())
            .output();
        let text = match output {
            Ok(output) => {
                let mut text = String::from_utf8_lossy(&[output.stdout, output.stderr].concat())
                    .trim_end()
                    .replace('\t', "    ");
                if !output.status.success() {
                    text.push_str(&format!("\n{}", output.status));
                }
                text
            }
            Err(e) => e.to_string(),
        };
        if send {
            self.chat.push_developer(format!("$ {command}\n{text}"));
        } else {
            self.chat.notice(text);
        }
    }

    pub fn save(&mut self, name: Option<String>) {
        if self.chat.is_streaming() || self.turn.awaiting_approval() {
            self.chat
                .notice("can't save while a turn is running".to_string());
            return;
        }
        let name = name
            .or_else(|| self.session_name.clone())
            .unwrap_or_else(session::timestamp_name);
        let messages: Vec<Message> = self
            .chat
            .messages()
            .iter()
            .filter(|m| match m {
                Message::Notice(_) | Message::Error(_) => false,
                Message::Chat(m) => !m.text.is_empty() || !m.images.is_empty(),
                _ => true,
            })
            .cloned()
            .collect();
        let session = Session {
            model: self.model.name().to_string(),
            effort: self.model.effort_label().to_string(),
            mode: self.chat.tools.label().to_string(),
            messages,
        };
        match session::save(&name, &session) {
            Ok(path) => {
                self.chat.notice(format!("saved {}", path.display()));
                self.session_name = Some(name);
            }
            Err(e) => self.chat.notice(e),
        }
    }

    pub fn restore(&mut self, name: String, session: Session) {
        self.clear();
        self.chat.extend(session.messages);
        self.chat.tools.set_mode(&session.mode);
        self.session_name = Some(name);
    }

    fn submit(&mut self, llm: &LlmClient) -> Option<Command> {
        let text = self.input.text().trim().to_string();
        let command = command::parse(&text);
        if (text.is_empty() && self.pending_images.is_empty())
            || (self.chat.is_streaming() && command.is_none())
        {
            return None;
        }
        self.input.commit(&text);
        if let Some(command) = command {
            return Some(command);
        }
        self.undone = None;
        if let Some(idx) = self.rewind.take()
            && idx <= self.chat.messages().len()
        {
            if self.chat.messages()[idx..]
                .iter()
                .any(|m| matches!(m, Message::Chat(m) if m.role == Role::Developer))
            {
                self.active_skills.clear();
            }
            self.undone = Some((idx, self.chat.drain_from(idx)));
            self.turn.clear_context_used();
            self.live_draft = None;
            self.view = ConversationView::default();
        }
        let images = std::mem::take(&mut self.pending_images);
        self.chat.push_user(text, images);
        self.turn.start(&mut self.chat, llm, &self.model);
        None
    }

    fn rewind_step(&mut self, back: bool) {
        if self.chat.is_streaming() {
            return;
        }
        let users: Vec<usize> = self
            .chat
            .messages()
            .iter()
            .enumerate()
            .filter_map(|(i, m)| matches!(m, Message::Chat(m) if m.role == Role::User).then_some(i))
            .collect();
        let target = match self.rewind {
            Some(current) if back => users.iter().rev().copied().find(|&i| i < current),
            Some(current) => users.iter().copied().find(|&i| i > current),
            None if back => users.last().copied(),
            _ => None,
        };
        let Some(target) = target else {
            if !back && self.rewind.is_some() {
                self.cancel_rewind();
            }
            return;
        };
        if self.rewind.is_none() {
            self.live_draft = Some((
                self.input.text().to_string(),
                std::mem::take(&mut self.pending_images),
            ));
        }
        let Message::Chat(message) = &self.chat.messages()[target] else {
            return;
        };
        let text = message.text.clone();
        let images = message.images.clone();
        self.input.load(text);
        self.pending_images = images;
        self.rewind = Some(target);
        self.view.scroll_to_message(target);
    }

    fn cancel_rewind(&mut self) {
        if let Some((text, images)) = self.live_draft.take() {
            self.input.load(text);
            self.pending_images = images;
        }
        self.rewind = None;
        self.view.scroll_to_bottom();
    }

    fn undo_rewind(&mut self) {
        if self.rewind.is_some() {
            return;
        }
        let Some((idx, tail)) = self.undone.take() else {
            return;
        };
        self.cancel();
        self.chat.truncate(idx);
        self.chat.extend(tail);
        self.view = ConversationView::default();
    }

    fn paste_image(&mut self) {
        match clipboard::image() {
            Some(image) => self.pending_images.push(image),
            None => self.chat.notice("no image in clipboard".to_string()),
        }
    }
}
