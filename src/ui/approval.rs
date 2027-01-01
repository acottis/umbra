use crate::builtins::Detail;
use crate::chat::ToolCall;
use crate::turn::Approval;
use crate::ui::Highlighter;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph, Widget, Wrap},
};

const ARGUMENTS_LIMIT: usize = 2000;

fn bold_if(on: bool) -> Style {
    if on {
        Style::default().bold()
    } else {
        Style::default()
    }
}

pub struct ApprovalBar<'a> {
    pub approval: &'a Approval,
    pub highlighter: &'a Highlighter,
}

impl ApprovalBar<'_> {
    pub fn height(&self, width: u16, max_height: u16) -> u16 {
        let rows = self.paragraph().line_count(width.max(1));
        (rows.saturating_add(2)).min(max_height as usize) as u16
    }

    fn paragraph(&self) -> Paragraph<'static> {
        let mut lines = Vec::new();
        for (index, (call, detail)) in self.approval.pending().enumerate() {
            match detail {
                Detail::Ask { question, options } => {
                    lines.extend(self.question(index, question, options))
                }
                _ => lines.extend(self.lines(index, call)),
            }
        }
        let editor = &self.approval.editor;
        if editor.editing() || !editor.text().is_empty() {
            let cursor = if editor.editing() { "▏" } else { "" };
            lines.push(Line::from(format!("comment: {}{cursor}", editor.text())));
        }
        Paragraph::new(lines).wrap(Wrap { trim: true })
    }

    fn question(&self, index: usize, question: &str, options: &[String]) -> Vec<Line<'static>> {
        let selected = index == self.approval.selected();
        let marker = Style::default().fg(Color::Magenta).bold();
        let mut lines = vec![Line::styled(question.to_string(), bold_if(selected))];
        for (number, option) in options.iter().enumerate() {
            let current = selected && number == self.approval.option();
            lines.push(Line::from(vec![
                Span::styled(if current { "> " } else { "  " }, marker),
                Span::styled(format!("{}. ", number + 1), marker),
                Span::styled(option.clone(), bold_if(current)),
            ]));
        }
        lines
    }

    fn lines(&self, index: usize, call: &ToolCall) -> Vec<Line<'static>> {
        let selected = index == self.approval.selected();
        let marker = Span::styled(
            if selected { "> " } else { "  " },
            Style::default().fg(Color::Magenta).bold(),
        );
        let name = Span::styled(
            format!("{} ", call.name),
            bold_if(selected).fg(Color::Magenta),
        );
        let mut lines = Vec::new();
        let (mut spans, all_arguments) = match &call.reason {
            Some(reason) => {
                lines.push(Line::from(vec![
                    marker,
                    Span::styled(reason.text.clone(), bold_if(selected)),
                ]));
                (vec![Span::raw("  "), name], &reason.arguments)
            }
            None => (vec![marker, name], &call.arguments),
        };
        if call.diff.is_none() {
            let arguments = &all_arguments[..all_arguments.floor_char_boundary(ARGUMENTS_LIMIT)];
            spans.extend(
                self.highlighter
                    .json_spans(arguments)
                    .into_iter()
                    .map(|span| if selected { span.bold() } else { span }),
            );
            if arguments.len() < all_arguments.len() {
                spans.push(Span::styled("…", Style::default().fg(Color::DarkGray)));
            }
        }
        lines.push(Line::from(spans));
        lines
    }
}

impl Widget for &ApprovalBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if !self.approval.is_waiting() {
            return;
        }
        let title = if self.approval.editor.editing() && self.approval.is_ask() {
            " enter send choice + comment · esc clear "
        } else if self.approval.editor.editing() {
            " enter done · esc clear "
        } else if self.approval.is_ask() {
            " ↑↓ select · enter answer · 1-9 pick · tab comment · n decline · esc decline all "
        } else {
            " ↑↓ select · y approve · n deny · tab comment · a approve all · esc deny all "
        };
        self.paragraph()
            .block(Block::bordered().title(title))
            .render(area, buf);
    }
}
