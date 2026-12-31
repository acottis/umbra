use crate::chat::ToolCall;
use crate::turn::Comment;
use crate::ui::Highlighter;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph, Widget, Wrap},
};

const ARGUMENTS_LIMIT: usize = 2000;

pub struct ApprovalBar<'a> {
    pub calls: &'a [ToolCall],
    pub selected: usize,
    pub comment: &'a Comment,
    pub highlighter: &'a Highlighter,
}

impl ApprovalBar<'_> {
    pub fn height(&self, width: u16, max_height: u16) -> u16 {
        let rows = self.paragraph().line_count(width.max(1));
        (rows.saturating_add(2)).min(max_height as usize) as u16
    }

    fn paragraph(&self) -> Paragraph<'static> {
        let mut lines: Vec<Line> = self
            .calls
            .iter()
            .enumerate()
            .map(|(index, call)| self.line(index, call))
            .collect();
        let cursor = if self.comment.editing() { "▏" } else { "" };
        if self.comment.editing() || !self.comment.text().is_empty() {
            lines.push(Line::from(format!(
                "comment: {}{cursor}",
                self.comment.text()
            )));
        }
        Paragraph::new(lines).wrap(Wrap { trim: true })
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
        let arguments = &call.arguments[..call.arguments.floor_char_boundary(ARGUMENTS_LIMIT)];
        spans.extend(
            self.highlighter
                .json_spans(arguments)
                .into_iter()
                .map(|span| if selected { span.bold() } else { span }),
        );
        if arguments.len() < call.arguments.len() {
            spans.push(Span::styled("…", Style::default().fg(Color::DarkGray)));
        }
        Line::from(spans)
    }
}

impl Widget for &ApprovalBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if self.calls.is_empty() {
            return;
        }
        self.paragraph()
            .block(Block::bordered().title(if self.comment.editing() {
                " enter done · esc clear "
            } else {
                " ↑↓ select · y approve · n deny · tab comment · a approve all · esc deny all "
            }))
            .render(area, buf);
    }
}
