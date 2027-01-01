use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::Line,
    widgets::{Clear, Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

pub struct Popup<'a> {
    pub items: &'a [String],
    pub selected: usize,
}

impl Widget for &Popup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if self.items.is_empty() {
            return;
        }
        let selected = self.selected.min(self.items.len() - 1);
        let cap = self.items.len().min(area.height.saturating_sub(2) as usize);
        if cap == 0 {
            return;
        }
        let start = (selected + 1).saturating_sub(cap);
        let visible = &self.items[start..start + cap];
        let width = visible
            .iter()
            .map(|m| m.width() + 4)
            .max()
            .unwrap_or(0)
            .min(area.width as usize) as u16;
        let height = (cap + 2) as u16;
        let popup_area = Rect {
            x: area.x,
            y: area.bottom().saturating_sub(height),
            width,
            height,
        };
        let lines: Vec<Line> = visible
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let style = if start + i == selected {
                    Style::default().bg(Color::DarkGray).bold()
                } else {
                    Style::default()
                };
                Line::styled(format!(" {m} "), style)
            })
            .collect();
        Clear.render(popup_area, buf);
        Paragraph::new(lines)
            .block(super::bordered_yellow())
            .render(popup_area, buf);
    }
}
