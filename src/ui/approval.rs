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
        let mut spans = vec![
            Span::styled(
                if selected { "> " } else { "  " },
                Style::default().fg(Color::Magenta).bold(),
            ),
            Span::styled(
                format!("tool: {} ", call.name),
                if selected {
                    Style::default().fg(Color::Magenta).bold()
                } else {
                    Style::default().fg(Color::Magenta)
                },
            ),
        ];
        spans.extend(json_spans(&call.arguments, selected));
        Line::from(spans)
    }
}

fn json_spans(text: &str, selected: bool) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut pos = 0;

    while pos < text.len() {
        let (end, color) = next_token(text, pos);

        let mut style = Style::default().fg(color);

        if selected {
            style = style.bold();
        }

        spans.push(Span::styled(text[pos..end].to_owned(), style));

        pos = end;
    }

    spans
}

fn next_token(text: &str, pos: usize) -> (usize, Color) {
    let bytes = text.as_bytes();

    match bytes[pos] {
        b'"' => {
            let mut end = pos + 1;

            while end < bytes.len() {
                match bytes[end] {
                    b'\\' => end = (end + 2).min(bytes.len()),
                    b'"' => {
                        end += 1;
                        break;
                    }
                    _ => end += 1,
                }
            }

            let is_key = text[end..]
                .trim_start_matches(char::is_whitespace)
                .starts_with(':');

            (end, if is_key { Color::Cyan } else { Color::Green })
        }
        b'-' | b'0'..=b'9' => (
            scan(bytes, pos, |b| {
                matches!(b, b'-' | b'+' | b'0'..=b'9' | b'.' | b'e' | b'E')
            }),
            Color::Yellow,
        ),
        b' ' | b'\t' | b'\n' | b'\r' => (
            scan(bytes, pos, |b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')),
            Color::Reset,
        ),
        byte if byte.is_ascii_alphabetic() => (
            scan(bytes, pos, |b| matches!(b, b'a'..=b'z' | b'A'..=b'Z')),
            Color::Magenta,
        ),
        _ => (pos + 1, Color::DarkGray),
    }
}

fn scan(bytes: &[u8], pos: usize, matches: fn(u8) -> bool) -> usize {
    let mut end = pos;

    while end < bytes.len() && matches(bytes[end]) {
        end += 1;
    }

    end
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
