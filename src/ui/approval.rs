use crate::chat::ToolCall;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph, Widget, Wrap},
};

pub struct ApprovalBar<'a> {
    pub calls: &'a [ToolCall],
    pub selected: usize,
}

impl ApprovalBar<'_> {
    pub fn height(&self, width: u16, max_height: u16) -> u16 {
        let rows: usize = self
            .calls
            .iter()
            .enumerate()
            .map(|(index, call)| {
                Paragraph::new(self.line(index, call))
                    .wrap(Wrap { trim: true })
                    .line_count(width.max(1))
            })
            .sum();
        (rows.saturating_add(2)).min(max_height as usize) as u16
    }

    fn line(&self, index: usize, call: &ToolCall) -> Line<'static> {
        let selected = index == self.selected;
        Line::from(vec![
            Span::styled(
                if selected { "> " } else { "  " },
                Style::default().fg(Color::Magenta).bold(),
            ),
            Span::styled(
                format!("tool: {} {}", call.name, call.arguments),
                if selected {
                    Style::default().fg(Color::Magenta).bold()
                } else {
                    Style::default().fg(Color::Magenta)
                },
            ),
        ])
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
            .enumerate()
            .map(|(index, call)| self.line(index, call))
            .collect();
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(
                Block::bordered()
                    .title(" ↑↓ select · y approve · n deny · a approve all · esc deny all "),
            )
            .render(area, buf);
    }
}
