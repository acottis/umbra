use crate::builtins::Detail;
use crate::chat::ToolCall;
use crate::turn::Approval;
use crate::ui::{Highlighter, dim, magenta_bold, shell_command};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};

const ARGUMENTS_LIMIT: usize = 2000;

fn bold_if(on: bool) -> Style {
    Style::default().add_modifier(if on {
        Modifier::BOLD
    } else {
        Modifier::empty()
    })
}

fn truncate(text: &str, limit: usize) -> (&str, bool) {
    let end = text.floor_char_boundary(limit.min(text.len()));
    (&text[..end], end < text.len())
}

fn ellipsis() -> Span<'static> {
    Span::styled("…", dim())
}

fn bold_spans(spans: Vec<Span<'static>>, selected: bool) -> Vec<Span<'static>> {
    spans
        .into_iter()
        .map(|span| if selected { span.bold() } else { span })
        .collect()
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
        let title = match (approval.editor.editing(), approval.is_ask()) {
            (true, true) => " enter send choice + comment · esc clear ",
            (true, _) => " enter done · esc clear ",
            (_, true) => {
                " ↑↓ select · enter answer · 1-9 pick · tab comment · n decline · esc decline all "
            }
            _ => " ↑↓ select · y approve · n deny · tab comment · a approve all · esc deny all ",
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
            lines.push(Line::from(format!(
                "comment: {}{}",
                editor.text(),
                if editor.editing() { "▏" } else { "" }
            )));
        }
        Paragraph::new(lines).wrap(Wrap { trim: true })
    }

    fn question(
        selected: bool,
        selected_option: usize,
        question: &str,
        options: &[String],
    ) -> Vec<Line<'static>> {
        let marker = magenta_bold();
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
        let marker = Span::styled(if selected { "> " } else { "  " }, magenta_bold());
        let name = Span::styled(call.name.clone(), bold_if(selected).fg(Color::Magenta));
        let mut lines = Vec::new();
        let (mut spans, all_arguments) = if let Some(reason) = &call.reason {
            lines.push(Line::from(vec![
                marker,
                name,
                Span::raw(" — "),
                Span::styled(reason.text.clone(), bold_if(selected)),
            ]));
            (vec![Span::raw("  ")], &reason.arguments)
        } else {
            (vec![marker, name, Span::raw(" ")], &call.arguments)
        };
        if !matches!(detail, Detail::Diff(_)) && shell_command(call).is_none() {
            let (arguments, truncated) = truncate(all_arguments, ARGUMENTS_LIMIT);
            spans.extend(bold_spans(highlighter.json_spans(arguments), selected));
            if truncated {
                spans.push(ellipsis());
            }
            lines.push(Line::from(spans));
        } else if call.reason.is_none() {
            lines.push(Line::from(spans));
        }
        lines
    }
}

impl Widget for ApprovalBar {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.paragraph
            .block(
                super::bordered_yellow()
                    .title(self.title)
                    .title_top(self.status),
            )
            .render(area, buf);
    }
}
