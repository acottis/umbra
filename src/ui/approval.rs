use crate::chat::ToolCall;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::Line,
    widgets::{Block, Paragraph, Widget},
};

pub struct ApprovalBar<'a> {
    pub calls: &'a [ToolCall],
}

impl ApprovalBar<'_> {
    pub fn height(&self, max_height: u16) -> u16 {
        (self.calls.len() as u16 + 2).min(max_height)
    }
}

impl Widget for &ApprovalBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if self.calls.is_empty() {
            return;
        }
        let lines: Vec<Line> = self
            .calls
            .iter()
            .map(|call| {
                Line::styled(
                    format!("tool: {} {}", call.name, call.arguments),
                    Style::default().fg(Color::Magenta).bold(),
                )
            })
            .collect();
        Paragraph::new(lines)
            .block(Block::bordered().title(" approve (y) / deny (n) "))
            .render(area, buf);
    }
}
