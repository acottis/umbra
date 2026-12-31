use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Default)]
pub struct Comment {
    text: String,
    editing: bool,
}

impl Comment {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn on_key(&mut self, key: KeyEvent) -> bool {
        if !self.editing {
            self.editing = key.code == KeyCode::Tab;
            return self.editing;
        }
        let chord = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Enter | KeyCode::Tab => self.editing = false,
            KeyCode::Esc => *self = Self::default(),
            KeyCode::Backspace => {
                self.text.pop();
            }
            KeyCode::Char(c) if !chord => self.text.push(c),
            _ => {}
        }
        true
    }

    pub fn paste(&mut self, text: &str) -> bool {
        if self.editing {
            self.text.push_str(text);
        }
        self.editing
    }

    pub fn take(&mut self) -> Option<String> {
        let text = std::mem::take(self).text;
        Some(text).filter(|text| !text.is_empty())
    }
}
