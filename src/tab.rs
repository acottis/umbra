use std::collections::BTreeSet;
use std::sync::Arc;

use crate::chat::{Chat, Image, Message, Role};
use crate::client::LlmClient;
use crate::command;
use crate::input::InputEditor;
use crate::skills::SkillRegistry;
use crate::turn::{TaggedEvent, Turn};
use crate::ui::{Completer, ConversationView, InputBoxState};
use tokio::sync::mpsc::UnboundedSender;
use tools::ToolRegistry;

pub struct Tab {
    pub id: u64,
    pub chat: Chat,
    pub input: InputEditor,
    pub input_state: InputBoxState,
    pub view: ConversationView,
    pub completer: Completer,
    pub turn: Turn,
    pub pending_images: Vec<Image>,
    pub rewind: Option<usize>,
    pub live_draft: Option<(String, Vec<Image>)>,
    pub undone: Option<(usize, Vec<Message>)>,
    pub skills: Arc<SkillRegistry>,
    pub active_skills: BTreeSet<String>,
}

impl Tab {
    pub fn new(id: u64, tx: UnboundedSender<TaggedEvent>, registry: Arc<SkillRegistry>) -> Tab {
        Tab {
            id,
            chat: Chat::default(),
            input: InputEditor::default(),
            input_state: InputBoxState::default(),
            view: ConversationView::default(),
            completer: Completer::default(),
            turn: Turn::new(id, tx),
            pending_images: Vec::new(),
            rewind: None,
            live_draft: None,
            undone: None,
            skills: Arc::clone(&registry),
            active_skills: BTreeSet::new(),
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

    pub fn clear(&mut self) {
        self.turn.cancel(&mut self.chat);
        self.chat.clear();
        self.pending_images.clear();
        self.rewind = None;
        self.live_draft = None;
        self.undone = None;
        self.view = ConversationView::default();
        self.active_skills.clear();
    }

    pub fn submit(&mut self, llm: &LlmClient, tools: &ToolRegistry) -> Option<command::Command> {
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
        self.turn.start(&mut self.chat, llm, tools);
        None
    }

    pub fn rewind_step(&mut self, back: bool) {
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

    pub fn cancel_rewind(&mut self) {
        if let Some((text, images)) = self.live_draft.take() {
            self.input.load(text);
            self.pending_images = images;
        }
        self.rewind = None;
        self.view.scroll_to_bottom();
    }

    pub fn undo_rewind(&mut self) {
        if self.rewind.is_some() {
            return;
        }
        let Some((idx, tail)) = self.undone.take() else {
            return;
        };
        self.turn.cancel(&mut self.chat);
        self.chat.truncate(idx);
        self.chat.extend(tail);
        self.view = ConversationView::default();
    }

    pub fn paste_image(&mut self) {
        match crate::clipboard::image() {
            Some(image) => self.pending_images.push(image),
            None => self.chat.notice("no image in clipboard".to_string()),
        }
    }
}
