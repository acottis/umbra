use crossterm::event::{KeyCode, KeyEvent};

use super::Editor;
use crate::builtins::{Detail, Pending};
use crate::chat::ToolCall;

pub struct Job {
    pub call: ToolCall,
    pub comment: Option<String>,
}

#[derive(Default)]
pub struct Approval {
    pending: Vec<(Job, Pending)>,
    selected: usize,
    option: usize,
    pub editor: Editor,
}

impl Approval {
    pub fn is_waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn pending(&self) -> impl Iterator<Item = (&ToolCall, &Detail)> {
        self.pending
            .iter()
            .map(|(job, pending)| (&job.call, &pending.detail))
    }

    pub fn detail(&self) -> Option<&Detail> {
        self.pending
            .get(self.selected)
            .map(|(_, pending)| &pending.detail)
    }

    pub fn is_ask(&self) -> bool {
        matches!(self.detail(), Some(Detail::Ask { .. }))
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Option<String> {
        if self.editor.editing() && key.code == KeyCode::Enter && self.is_ask() {
            self.editor.on_key(key);
            return self.answer(key.code);
        }
        if self.editor.on_key(key) {
            return None;
        }
        self.answer(key.code)
    }

    fn answer(&self, key: KeyCode) -> Option<String> {
        match (self.detail()?, key) {
            (Detail::Ask { options, .. }, KeyCode::Enter) => options.get(self.option).cloned(),
            (Detail::Ask { options, .. }, KeyCode::Char(c @ '1'..='9')) => {
                options.get(c as usize - '1' as usize).cloned()
            }
            (Detail::Ask { .. }, _) => None,
            (_, KeyCode::Char('y')) => Some(String::new()),
            _ => None,
        }
    }

    fn select(&mut self, selected: usize, option: usize) {
        if selected != self.selected {
            self.selected = selected;
            self.editor = Editor::default();
        }
        self.option = option;
    }

    fn options_at(&self, selected: usize) -> usize {
        match self
            .pending
            .get(selected)
            .map(|(_, pending)| &pending.detail)
        {
            Some(Detail::Ask { options, .. }) => options.len(),
            _ => 0,
        }
    }

    pub fn select_confirm(&mut self) -> bool {
        let confirm = self
            .pending
            .iter()
            .position(|(_, pending)| !matches!(pending.detail, Detail::Ask { .. }));
        if let Some(index) = confirm {
            self.select(index, self.option);
        }
        confirm.is_some()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn option(&self) -> usize {
        self.option
    }

    fn options(&self) -> usize {
        match self.detail() {
            Some(Detail::Ask { options, .. }) => options.len(),
            _ => 0,
        }
    }

    pub fn select_up(&mut self) {
        if self.option > 0 {
            self.option -= 1;
        } else if self.selected > 0 {
            let selected = self.selected - 1;
            self.select(selected, self.options_at(selected).saturating_sub(1));
        }
    }

    pub fn select_down(&mut self) {
        if self.option + 1 < self.options() {
            self.option += 1;
        } else if self.selected + 1 < self.pending.len() {
            self.select(self.selected + 1, 0);
        }
    }

    pub fn push(&mut self, job: Job, pending: Pending) {
        self.pending.push((job, pending));
    }

    pub fn take(&mut self) -> (Job, Pending) {
        let (mut job, pending) = self.pending.remove(self.selected);
        job.comment = self.editor.take().or(job.comment);
        self.selected = self.selected.min(self.pending.len().saturating_sub(1));
        self.option = 0;
        (job, pending)
    }
}
