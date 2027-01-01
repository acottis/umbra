use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

pub struct TabInfo {
    pub title: String,
    pub streaming: bool,
}

pub struct TabsBar<'a> {
    pub tabs: &'a [TabInfo],
    pub active: usize,
}

const NEW_TAB_LABEL: &str = " + ";

fn tab_label(index: usize, tab: &TabInfo) -> String {
    format!(
        " {}: {}{} ",
        index + 1,
        tab.title,
        if tab.streaming { " ●" } else { "" }
    )
}

pub fn tab_action_at(mouse: MouseEvent, area: Rect, tabs: &[TabInfo]) -> Option<TabAction> {
    if mouse.kind != MouseEventKind::Down(MouseButton::Left)
        || !area.contains(Position::new(mouse.column, mouse.row))
    {
        return None;
    }
    let mut x = area.x;
    for (index, tab) in tabs.iter().enumerate() {
        let end = x.saturating_add(tab_label(index, tab).width() as u16);
        if (x..end).contains(&mouse.column) {
            return Some(TabAction::Switch(index));
        }
        x = end;
    }
    let end = x.saturating_add(NEW_TAB_LABEL.width() as u16);
    (x..end).contains(&mouse.column).then_some(TabAction::New)
}

pub enum TabAction {
    Switch(usize),
    New,
    Close,
}

pub fn tab_action(key: KeyEvent, tab_count: usize) -> Option<TabAction> {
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
                Span::styled(tab_label(i, tab), style)
            })
            .chain([Span::styled(NEW_TAB_LABEL, Style::default())])
            .collect();
        Paragraph::new(Line::from(spans)).render(area, buf);
    }
}
