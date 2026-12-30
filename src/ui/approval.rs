use crate::chat::ToolCall;
use crate::ui::Highlighter;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph, Widget, Wrap},
};

pub struct ApprovalBar<'a> {
    pub calls: &'a [ToolCall],
    pub selected: usize,
    pub highlighter: &'a Highlighter,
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
        let mut spans = vec![
            Span::styled(
                if selected { "> " } else { "  " },
                Style::default().fg(Color::Magenta).bold(),
            ),
            Span::styled(
                format!("{} ", call.name),
                if selected {
                    Style::default().fg(Color::Magenta).bold()
                } else {
                    Style::default().fg(Color::Magenta)
                },
            ),
        ];
        spans.extend(
            self.highlighter
                .json_spans(&call.arguments)
                .into_iter()
                .map(|span| if selected { span.bold() } else { span }),
        );
        Line::from(spans)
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
