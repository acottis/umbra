use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};

pub struct TabInfo {
    pub title: String,
    pub streaming: bool,
}

pub struct TabsBar<'a> {
    pub tabs: &'a [TabInfo],
    pub active: usize,
}

pub enum TabAction {
    Switch(usize),
    New,
    Close,
}

impl TabsBar<'_> {
    pub fn on_key(key: KeyEvent, tab_count: usize) -> Option<TabAction> {
        if !key.modifiers.contains(KeyModifiers::ALT) {
            return None;
        }
        match key.code {
            KeyCode::Char(c @ '1'..='9') => {
                let idx = c as usize - '1' as usize;
                (idx < tab_count).then_some(TabAction::Switch(idx))
            }
            KeyCode::Char('t') => Some(TabAction::New),
            KeyCode::Char('w') => Some(TabAction::Close),
            _ => None,
        }
    }
}

impl Widget for &TabsBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let spans: Vec<Span<'static>> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                let style = if i == self.active {
                    Style::default().bg(Color::DarkGray).bold()
                } else {
                    Style::default()
                };
                Span::styled(
                    format!(
                        " {}: {}{} ",
                        i + 1,
                        tab.title,
                        if tab.streaming { " ●" } else { "" }
                    ),
                    style,
                )
            })
            .chain([Span::styled(" + ", Style::default())])
            .collect();
        Paragraph::new(Line::from(spans)).render(area, buf);
    }
}
