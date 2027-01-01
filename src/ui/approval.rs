use crate::builtins::Detail;
use crate::chat::ToolCall;
use crate::turn::Approval;
use crate::ui::Highlighter;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};

const ARGUMENTS_LIMIT: usize = 2000;

fn bold_if(on: bool) -> Style {
    if on {
        Style::default().bold()
    } else {
        Style::default()
    }
}

pub struct ApprovalBar {
    paragraph: Paragraph<'static>,
    title: &'static str,
    status: Line<'static>,
}

impl ApprovalBar {
    pub fn new(
        approval: &Approval,
        highlighter: &Highlighter,
        mode: &str,
        color: Color,
        model: &str,
        effort: &str,
    ) -> Option<Self> {
        if !approval.is_waiting() {
            return None;
        }
        let title = if approval.editor.editing() && approval.is_ask() {
            " enter send choice + comment · esc clear "
        } else if approval.editor.editing() {
            " enter done · esc clear "
        } else if approval.is_ask() {
            " ↑↓ select · enter answer · 1-9 pick · tab comment · n decline · esc decline all "
        } else {
            " ↑↓ select · y approve · n deny · tab comment · a approve all · esc deny all "
        };
        Some(Self {
            paragraph: Self::paragraph(approval, highlighter),
            title,
            status: super::status_title(mode, color, model, effort),
        })
    }

    pub fn height(&self, width: u16, max_height: u16) -> u16 {
        let rows = self.paragraph.line_count(width.max(1));
        (rows.saturating_add(2)).min(max_height as usize) as u16
    }

    fn paragraph(approval: &Approval, highlighter: &Highlighter) -> Paragraph<'static> {
        let (selected, option) = approval.selection();
        let mut lines = Vec::new();
        for (index, (call, detail)) in approval.pending().enumerate() {
            match detail {
                Detail::Ask { question, options } => {
                    lines.extend(Self::question(index == selected, option, question, options))
                }
                _ => lines.extend(Self::lines(highlighter, index == selected, call, detail)),
            }
        }
        let editor = &approval.editor;
        if editor.editing() || !editor.text().is_empty() {
            let cursor = if editor.editing() { "▏" } else { "" };
            lines.push(Line::from(format!("comment: {}{cursor}", editor.text())));
        }
        Paragraph::new(lines).wrap(Wrap { trim: true })
    }

    fn question(
        selected: bool,
        selected_option: usize,
        question: &str,
        options: &[String],
    ) -> Vec<Line<'static>> {
        let marker = Style::default().fg(Color::Magenta).bold();
        let mut lines = vec![Line::styled(question.to_string(), bold_if(selected))];
        for (number, option) in options.iter().enumerate() {
            let current = selected && number == selected_option;
            lines.push(Line::from(vec![
                Span::styled(if current { "> " } else { "  " }, marker),
                Span::styled(format!("{}. ", number + 1), marker),
                Span::styled(option.clone(), bold_if(current)),
            ]));
        }
        lines
    }

    fn lines(
        highlighter: &Highlighter,
        selected: bool,
        call: &ToolCall,
        detail: &Detail,
    ) -> Vec<Line<'static>> {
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
        if !matches!(detail, Detail::Diff(_)) {
            let arguments = &all_arguments[..all_arguments.floor_char_boundary(ARGUMENTS_LIMIT)];
            spans.extend(
                highlighter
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

impl Widget for ApprovalBar {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.paragraph
            .block(super::bordered_yellow().title(self.title).title_top(self.status))
            .render(area, buf);
    }
}
