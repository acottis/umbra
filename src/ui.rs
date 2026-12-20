use std::borrow::Cow;
use std::io::{self, Write};

use crate::chat::{Message, Role};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

fn role_label(role: Role) -> &'static str {
    match role {
        Role::User => "user: ",
        Role::Assistant => "assistant: ",
        Role::Developer => "developer: ",
    }
}

fn message_styles(msg: &Message) -> (Style, Style) {
    match msg {
        Message::Chat(m) if m.is_error => (
            Style::default().fg(Color::Red).bold(),
            Style::default().fg(Color::Red),
        ),
        Message::Chat(m) if m.role == Role::User => {
            (Style::default().fg(Color::Cyan).bold(), Style::default())
        }
        Message::Chat(m) if m.role == Role::Assistant => {
            (Style::default().fg(Color::Green).bold(), Style::default())
        }
        Message::ToolCall(_) | Message::ToolOutput(_) => {
            (Style::default().fg(Color::Magenta).bold(), Style::default())
        }
        Message::Thinking(_) | Message::Notice(_) => (
            Style::default().fg(Color::DarkGray),
            Style::default().fg(Color::DarkGray),
        ),
        Message::Chat(_) => (Style::default().fg(Color::Yellow).bold(), Style::default()),
    }
}

fn styled_lines(
    body: &str,
    label: Option<(&'static str, Style)>,
    body_style: Style,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (j, row) in body.split('\n').enumerate() {
        let mut spans: Vec<Span<'static>> = Vec::new();
        if j == 0
            && let Some((text, style)) = label
        {
            spans.push(Span::styled(text, style));
        }
        spans.extend(bold_spans(row, body_style));
        lines.push(Line::from(spans));
    }
    lines.push(Line::default());
    lines
}

fn collapsed_preview(output: &str) -> Cow<'_, str> {
    let total = output.lines().count();
    match output.lines().next() {
        Some(first) if total > 1 => Cow::Owned(format!(
            "{first}\n… (+{} more lines, click to expand)",
            total - 1
        )),
        _ => Cow::Borrowed(output),
    }
}

fn message_lines(msg: &Message) -> Vec<Line<'static>> {
    if matches!(msg, Message::Chat(m) if m.role == Role::Developer) {
        return Vec::new();
    }
    let (label_style, body_style) = message_styles(msg);
    let (label, body) = match msg {
        Message::Chat(m) => (role_label(m.role), Cow::Borrowed(m.text.as_str())),
        Message::Thinking(t) => (
            "thinking: ",
            if t.expanded {
                Cow::Borrowed(t.text.as_str())
            } else {
                collapsed_preview(&t.text)
            },
        ),
        Message::ToolCall(call) => (
            "tool: ",
            Cow::Owned(format!("{} {}", call.name, call.arguments)),
        ),
        Message::ToolOutput(out) => (
            "tool result: ",
            if out.expanded {
                Cow::Borrowed(out.output.as_str())
            } else {
                collapsed_preview(&out.output)
            },
        ),
        Message::Notice(text) => ("notice: ", Cow::Borrowed(text.as_str())),
    };
    styled_lines(&body, Some((label, label_style)), body_style)
}

fn bold_spans(text: &str, style: Style) -> Vec<Span<'static>> {
    let bold = style.bold();
    let mut spans = Vec::new();
    let mut seg = 0;
    let mut from = 0;
    let mut open = false;
    let mut open_at = 0;
    while let Some(rel) = text[from..].find('*') {
        let at = from + rel;
        if at > seg {
            spans.push(Span::styled(
                text[seg..at].to_owned(),
                if open { bold } else { style },
            ));
        }
        let mut end = at;
        while text[end..].starts_with('*') {
            end += 1;
        }
        open = !open;
        open_at = at;
        seg = end;
        from = end;
    }
    if open {
        spans.push(Span::styled(text[open_at..].to_owned(), style));
    } else if seg < text.len() {
        spans.push(Span::styled(text[seg..].to_owned(), style));
    }
    spans
}

fn wrapped_rows(line: &Line, width: usize) -> usize {
    Paragraph::new(line.clone())
        .wrap(Wrap { trim: true })
        .line_count(width.max(1) as u16)
}

#[derive(Default)]
pub struct ConversationView {
    pub lines: Vec<Line<'static>>,
    pub row_counts: Vec<usize>,
    pub total_rows: usize,
    msg_rows: Vec<usize>,
    rendered: usize,
    width: u16,
    tail_text: Option<String>,
    tail_lines: usize,
}

fn source_text(msg: &Message) -> &str {
    match msg {
        Message::Chat(m) => &m.text,
        Message::Thinking(t) => &t.text,
        Message::ToolCall(call) => &call.arguments,
        Message::ToolOutput(out) => &out.output,
        Message::Notice(text) => text,
    }
}

impl ConversationView {
    pub fn sync(&mut self, messages: &[Message], width: u16) {
        let stable = width == self.width && messages.len() == self.rendered;
        self.width = width;
        let grew = messages.last().is_some_and(|m| {
            self.tail_text
                .as_ref()
                .is_some_and(|tail| source_text(m).starts_with(tail.as_str()))
        });
        if stable && grew {
            let msg = messages.last().unwrap();
            if self
                .tail_text
                .as_ref()
                .is_some_and(|tail| source_text(msg) == tail.as_str())
            {
                return;
            }
            self.patch_tail(msg);
            return;
        }
        self.rebuild(messages);
    }

    fn rebuild(&mut self, messages: &[Message]) {
        self.lines.clear();
        self.row_counts.clear();
        self.msg_rows.clear();
        self.total_rows = 0;
        self.rendered = messages.len();
        self.tail_lines = 0;
        for m in messages.iter() {
            self.tail_lines = self.append_message(m);
        }
        self.tail_text = messages.last().map(|m| source_text(m).to_string());
    }

    fn view_width(&self) -> usize {
        self.width.max(1) as usize
    }

    fn append_message(&mut self, msg: &Message) -> usize {
        let width = self.view_width();
        let lines = message_lines(msg);
        let rows: Vec<usize> = lines.iter().map(|l| wrapped_rows(l, width)).collect();
        self.total_rows += rows.iter().sum::<usize>();
        self.msg_rows.push(rows.iter().sum());
        self.lines.extend_from_slice(&lines);
        self.row_counts.extend(rows);
        lines.len()
    }

    pub fn message_at(&self, row: usize) -> Option<usize> {
        let mut start = 0;
        for (i, &count) in self.msg_rows.iter().enumerate() {
            if row < start + count {
                return Some(i);
            }
            start += count;
        }
        None
    }

    pub fn invalidate(&mut self) {
        self.tail_text = None;
    }

    fn patch_tail(&mut self, msg: &Message) {
        let width = self.view_width();
        let drawn = self.tail_lines;
        let removed: usize = self.row_counts[self.row_counts.len() - drawn..]
            .iter()
            .sum();
        self.lines.truncate(self.lines.len() - drawn);
        self.row_counts.truncate(self.row_counts.len() - drawn);
        self.total_rows -= removed;
        self.msg_rows.pop();
        let lines = message_lines(msg);
        let rows: Vec<usize> = lines.iter().map(|l| wrapped_rows(l, width)).collect();
        self.total_rows += rows.iter().sum::<usize>();
        self.tail_lines = lines.len();
        self.msg_rows.push(rows.iter().sum());
        self.lines.extend_from_slice(&lines);
        self.row_counts.extend(rows);
        let text = source_text(msg);
        match self.tail_text.as_mut() {
            Some(tail) => tail.push_str(&text[tail.len()..]),
            None => self.tail_text = Some(text.to_string()),
        }
    }
}

pub struct Conversation<'a> {
    pub lines: &'a [Line<'static>],
    pub rows: &'a [usize],
    pub scroll: u16,
}

impl Widget for Conversation<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut idx = 0;
        let mut skip = self.scroll as usize;
        let mut y = 0;
        while idx < self.lines.len() {
            if skip >= self.rows[idx] {
                skip -= self.rows[idx];
                idx += 1;
                continue;
            }
            let visible = (self.rows[idx] - skip).min((area.height - y) as usize) as u16;
            Paragraph::new(self.lines[idx].clone())
                .wrap(Wrap { trim: true })
                .scroll((skip as u16, 0))
                .render(
                    Rect {
                        x: area.x,
                        y: area.y + y,
                        width: area.width,
                        height: visible,
                    },
                    buf,
                );
            y += visible;
            if y >= area.height {
                break;
            }
            idx += 1;
            skip = 0;
        }
    }
}

const SELECT_BG: Color = Color::DarkGray;

#[derive(Clone, Copy)]
pub struct Selection {
    anchor: Position,
    focus: Position,
}

impl Selection {
    pub fn new(pos: Position) -> Self {
        Self {
            anchor: pos,
            focus: pos,
        }
    }

    pub fn drag_to(&mut self, pos: Position) {
        self.focus = pos;
    }

    pub fn text(&self, rows: &[String]) -> String {
        let (lo, hi) = self.ordered();
        let mut parts = Vec::new();
        for y in lo.y..=hi.y {
            let Some(row) = rows.get(y as usize) else {
                continue;
            };
            let (from, to) = selection_span(lo, hi, y);
            let from = char_index(row, from.min(row.width()));
            let to = char_index(row, to.min(row.width()));
            parts.push(row[from..to].to_string());
        }
        parts.join("\n")
    }

    fn ordered(&self) -> (Position, Position) {
        if (self.anchor.y, self.anchor.x) <= (self.focus.y, self.focus.x) {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
}

fn selection_span(lo: Position, hi: Position, y: u16) -> (usize, usize) {
    if lo.y == hi.y {
        (lo.x.min(hi.x) as usize, lo.x.max(hi.x) as usize)
    } else if y == lo.y {
        (lo.x as usize, usize::MAX)
    } else if y == hi.y {
        (0, hi.x as usize)
    } else {
        (0, usize::MAX)
    }
}

pub fn update_selection(buf: &mut Buffer, area: Rect, sel: &Selection) -> Vec<String> {
    let rows = extract_rows(buf, area);
    highlight_selection(buf, area, sel, &rows);
    rows
}

fn extract_rows(buf: &Buffer, area: Rect) -> Vec<String> {
    (0..area.height)
        .map(|y| {
            let mut row = String::new();
            let mut skip = 0;
            for x in 0..area.width {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let symbol = buf[(area.x + x, area.y + y)].symbol();
                skip = symbol.width().saturating_sub(1);
                row.push_str(symbol);
            }
            row.trim_end().to_string()
        })
        .collect()
}

fn highlight_selection(buf: &mut Buffer, area: Rect, sel: &Selection, rows: &[String]) {
    let (lo, hi) = sel.ordered();
    for y in lo.y..=hi.y {
        let Some(row) = rows.get(y as usize) else {
            continue;
        };
        let width = row.width();
        let (from, to) = selection_span(lo, hi, y);
        for x in from.min(width)..to.min(width) {
            buf[(area.x + x as u16, area.y + y)].set_style(Style::new().bg(SELECT_BG));
        }
    }
}

fn char_index(row: &str, col: usize) -> usize {
    let mut width = 0;
    for (byte, c) in row.char_indices() {
        if width >= col {
            return byte;
        }
        width += c.width().unwrap_or(0);
    }
    row.len()
}

const CLIPBOARD_LIMIT: usize = 32 * 1024;

pub fn copy_to_clipboard(text: &str) {
    let truncated = &text[..text.floor_char_boundary(CLIPBOARD_LIMIT)];
    let encoded = STANDARD.encode(truncated);
    let mut stdout = io::stdout().lock();
    let _ = write!(stdout, "\x1b]52;c;{encoded}\x07");
    let _ = stdout.flush();
}

fn wrap_segments(line: &str, width: usize) -> Vec<(usize, usize)> {
    let width = width.max(1);
    let mut segs = Vec::new();
    let mut seg_start = 0;
    let mut cur_w = 0;
    let mut space_at: Option<usize> = None;
    for (byte, c) in line.char_indices() {
        let w = c.width().unwrap_or(0);
        if c.is_whitespace() {
            cur_w += w;
            space_at = Some(byte + c.len_utf8());
            continue;
        }
        if cur_w + w > width && cur_w > 0 {
            match space_at {
                Some(sb) if sb > seg_start => {
                    segs.push((seg_start, sb));
                    seg_start = sb;
                }
                _ => {
                    segs.push((seg_start, byte));
                    seg_start = byte;
                }
            }
            cur_w = 0;
        }
        cur_w += w;
        space_at = None;
    }
    segs.push((seg_start, line.len()));
    segs
}

pub fn input_rows(input: &str, width: usize) -> usize {
    input
        .split('\n')
        .map(|l| wrap_segments(l, width).len())
        .sum()
}

pub fn input_view<'a>(
    input: &'a str,
    cursor: usize,
    avail_w: usize,
    avail_h: usize,
) -> (Vec<Line<'a>>, u16, u16) {
    let width = avail_w.max(1);
    let avail_h = avail_h.max(1);

    let lines: Vec<&str> = input.split('\n').collect();
    let segs: Vec<Vec<(usize, usize)>> = lines.iter().map(|l| wrap_segments(l, width)).collect();

    let mut line_idx = 0;
    let mut col = cursor;
    while line_idx + 1 < lines.len() && col > lines[line_idx].chars().count() {
        col -= lines[line_idx].chars().count() + 1;
        line_idx += 1;
    }
    let text = lines[line_idx];
    let cur_byte = text.char_indices().nth(col).map_or(text.len(), |(b, _)| b);
    let line_segs = &segs[line_idx];
    let si = line_segs
        .iter()
        .position(|&(_, e)| cur_byte < e)
        .unwrap_or(line_segs.len() - 1);
    let rows_before: usize = segs[..line_idx].iter().map(|v| v.len()).sum();
    let cursor_row = rows_before + si;
    let cursor_col = text[line_segs[si].0..cur_byte].width();

    let total_rows: usize = segs.iter().map(|v| v.len()).sum();
    let top = total_rows.saturating_sub(avail_h).min(cursor_row);

    let mut out = Vec::new();
    let mut cursor_pos = (0usize, cursor_col);
    let mut abs_row = 0;
    'rows: for (li, text) in lines.iter().enumerate() {
        for &(s, e) in &segs[li] {
            if abs_row >= top + avail_h {
                break 'rows;
            }
            if abs_row >= top {
                if abs_row == cursor_row {
                    cursor_pos = (out.len(), cursor_col);
                }
                out.push(Line::from(&text[s..e]));
            }
            abs_row += 1;
        }
    }
    let cursor_col = cursor_pos.1.min(avail_w.saturating_sub(1));
    (out, cursor_pos.0 as u16, cursor_col as u16)
}
