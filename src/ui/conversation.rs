use std::borrow::Cow;
use std::collections::HashSet;
use std::io;

use crate::builtins::AskUser;
use crate::chat::{Message, Role, ToolCall};
use crate::ui::{Highlighter, MarkdownState, chip_lines};
use crossterm::clipboard::CopyToClipboard;
use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use crossterm::execute;
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Paragraph, StatefulWidget, Widget, Wrap},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const WHEEL_LINES: u16 = 3;
const SELECT_BG: Color = Color::DarkGray;
const CLIPBOARD_LIMIT: usize = 32 * 1024;

fn collapsed_preview(output: &str) -> String {
    let total = output.lines().count();
    match output.lines().next() {
        Some(first) if total > 1 => {
            format!("{first}\n… (+{} more lines, click to expand)", total - 1)
        }
        _ => output.to_string(),
    }
}

fn tool_title(call: &ToolCall) -> String {
    if let Some(reason) = &call.reason {
        return format!("{} — {}", call.name, reason.text);
    }
    if call.diff.is_some() {
        return call.name.clone();
    }
    let body = AskUser::describe(call);
    format!("{} {}", call.name, body.as_ref().unwrap_or(&call.arguments))
}

fn source_text(msg: &Message) -> Cow<'_, str> {
    match msg {
        Message::Chat(m) => Cow::Borrowed(&m.text),
        Message::Thinking(t) => Cow::Borrowed(&t.text),
        Message::ToolCall(call) => Cow::Borrowed(&call.arguments),
        Message::ToolOutput(out) => out.text(),
        Message::Notice(text) => Cow::Borrowed(text),
        Message::Error(text) => Cow::Borrowed(text),
    }
}

fn message_lines(
    msg: &Message,
    expanded: bool,
    from: usize,
    dimmed: bool,
    highlighter: &Highlighter,
    state: &mut MarkdownState,
) -> Vec<Line<'static>> {
    let plain = Style::default();
    let dim = plain.fg(Color::DarkGray);
    let tool = plain.fg(Color::Magenta).bold();
    let collapsible = |text| {
        if expanded {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(collapsed_preview(text))
        }
    };
    let (label, label_style, body_style, body) = match msg {
        Message::Chat(m) if m.role == Role::Developer => (
            "developer: ",
            dim.bold(),
            dim,
            Cow::Borrowed(m.text.as_str()),
        ),
        Message::Chat(m) => {
            let (label, color) = match m.role {
                Role::User => ("user: ", Color::Cyan),
                _ => ("assistant: ", Color::Green),
            };
            (
                label,
                plain.fg(color).bold(),
                plain,
                Cow::Borrowed(m.text.as_str()),
            )
        }
        Message::Error(text) => {
            let red = plain.fg(Color::Red);
            ("error: ", red.bold(), red, Cow::Borrowed(text.as_str()))
        }
        Message::Thinking(t) => ("thinking: ", dim, dim, collapsible(&t.text)),
        Message::ToolCall(call) => ("tool: ", tool, plain, Cow::Owned(tool_title(call))),
        Message::ToolOutput(out) => {
            let text = out.text().replace('\t', "    ");
            let body_style = if out.is_error() {
                plain.fg(Color::Red)
            } else {
                plain
            };
            let body = if expanded {
                Cow::Owned(text)
            } else {
                let preview = collapsed_preview(&text);
                if preview.chars().count() > 200 {
                    let mut preview: String = preview.chars().take(200).collect();
                    preview.push_str("… (click to expand)");
                    Cow::Owned(preview)
                } else {
                    Cow::Owned(preview)
                }
            };
            ("tool result: ", tool, body_style, body)
        }
        Message::Notice(text) => ("notice: ", dim, dim, Cow::Borrowed(text.as_str())),
    };
    let (label_style, body_style) = if dimmed {
        (dim, dim)
    } else {
        (label_style, body_style)
    };
    let markdown = !dimmed
        && match msg {
            Message::Chat(m) => m.role != Role::Developer,
            Message::Notice(_) => true,
            _ => false,
        };
    let mut lines: Vec<Line> = if markdown {
        highlighter.markdown_lines(state, &body[from..])
    } else {
        body[from..]
            .split('\n')
            .map(|row| Line::from(bold_spans(row, body_style)))
            .collect()
    };
    if from == 0 {
        lines[0].spans.insert(0, Span::styled(label, label_style));
        if let Message::Chat(m) = msg
            && !m.images.is_empty()
        {
            lines.splice(1..1, chip_lines(&m.images));
        }
    }
    if let Message::ToolCall(call) = msg {
        if let Some(diff) = &call.diff {
            lines.extend(super::diff::diff_lines(diff, highlighter));
        } else if let Some(reason) = &call.reason {
            lines.push(Line::styled(reason.arguments.clone(), dim));
        }
    }
    lines.push(Line::default());
    lines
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

#[derive(Default)]
pub struct ConversationView {
    layout: Vec<Vec<(Line<'static>, usize)>>,
    tail_text: String,
    tail_state: Option<MarkdownState>,
    width: u16,
    diffs: usize,
    expanded: HashSet<usize>,
    scroll: u16,
    scroll_max: u16,
    total_rows: usize,
    follow: bool,
    rewind: Option<usize>,
    scroll_to: Option<usize>,
    area: Rect,
    selection: Option<Selection>,
    selection_rows: Vec<String>,
    dragging: bool,
    dragged: bool,
    last_scroll: u16,
}

impl StatefulWidget for &Conversation<'_> {
    type State = ConversationView;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Self::State) {
        state.area = area;
        state.sync(self.messages, area.width, self.rewind, self.highlighter);
        state.clamp_scroll(area.height);
        if let Some(index) = state.scroll_to.take() {
            let offset: usize = state
                .layout
                .iter()
                .take(index)
                .flatten()
                .map(|(_, rows)| *rows)
                .sum();
            state.scroll = offset.min(state.scroll_max as usize) as u16;
            state.follow = false;
        }
        state.render_lines(area, buf);
        state.selection_rows = match &state.selection {
            Some(selection) => {
                let rows = extract_rows(buf, area);
                highlight_selection(buf, area, selection, &rows);
                rows
            }
            None => Vec::new(),
        };
    }
}

impl ConversationView {
    fn render_lines(&self, area: Rect, buf: &mut Buffer) {
        let mut skip = self.scroll as usize;
        let mut y = 0;
        for (line, rows) in self.layout.iter().flatten() {
            if skip >= *rows {
                skip -= rows;
                continue;
            }
            if y >= area.height {
                break;
            }
            let visible = (rows - skip).min((area.height - y) as usize) as u16;
            Paragraph::new(line.clone())
                .wrap(Wrap { trim: false })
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
            skip = 0;
        }
    }

    pub fn scroll_up(&mut self, amount: u16) {
        let next = self.scroll.saturating_sub(amount);
        if next < self.scroll {
            self.follow = false;
            self.scroll = next;
        }
    }

    pub fn scroll_down(&mut self, amount: u16) {
        self.scroll = self.scroll.saturating_add(amount);
        if self.scroll >= self.scroll_max {
            self.scroll = self.scroll_max;
            self.follow = true;
        }
    }

    pub fn page_up(&mut self) {
        self.scroll_up(self.area.height.max(1));
    }

    pub fn page_down(&mut self) {
        self.scroll_down(self.area.height.max(1));
    }

    fn clamp_scroll(&mut self, height: u16) {
        self.scroll_max = self
            .total_rows
            .saturating_sub(height as usize)
            .min(u16::MAX as usize) as u16;
        if self.follow {
            self.scroll = self.scroll_max;
        } else {
            self.scroll = self.scroll.min(self.scroll_max);
        }
        let delta = self.last_scroll as i64 - self.scroll as i64;
        self.last_scroll = self.scroll;
        if delta != 0
            && let Some(selection) = &mut self.selection
        {
            let shift = |y: u16| (y as i64 + delta).max(0) as u16;
            selection.anchor.y = shift(selection.anchor.y);
            selection.focus.y = shift(selection.focus.y);
        }
    }

    pub fn on_selection_key(&mut self, key: KeyEvent, streaming: bool) -> bool {
        if !self.has_selection() {
            return false;
        }
        match key.code {
            KeyCode::Char('y') if key.modifiers.is_empty() => {
                self.copy_selection();
                true
            }
            KeyCode::Esc if !streaming => {
                self.clear_selection();
                true
            }
            _ => {
                self.clear_selection();
                false
            }
        }
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    pub fn copy_selection(&mut self) {
        let Some(selection) = self.selection.take() else {
            return;
        };
        let text = selection.text(&self.selection_rows);
        if !text.is_empty() {
            let text = &text[..text.floor_char_boundary(CLIPBOARD_LIMIT)];
            let _ = execute!(io::stdout(), CopyToClipboard::to_clipboard_from(text));
        }
    }

    pub fn on_mouse(
        &mut self,
        mouse: MouseEvent,
        messages: &[Message],
        highlighter: &Highlighter,
    ) -> bool {
        let over = self.area.contains(Position::new(mouse.column, mouse.row));
        let pos = self.position(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp if over => self.scroll_up(WHEEL_LINES),
            MouseEventKind::ScrollDown if over => self.scroll_down(WHEEL_LINES),
            MouseEventKind::Down(MouseButton::Left) => {
                self.dragging = over;
                self.dragged = false;
                self.selection = over.then_some(Selection {
                    anchor: pos,
                    focus: pos,
                });
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                self.dragged = true;
                if let Some(selection) = &mut self.selection {
                    selection.focus = pos;
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.dragging && !self.dragged {
                    self.selection = None;
                    self.toggle_at(pos.y, messages, highlighter);
                }
                self.dragging = false;
            }
            MouseEventKind::Down(MouseButton::Right) if self.has_selection() => {
                self.copy_selection();
            }
            _ => return false,
        }
        true
    }

    fn position(&self, column: u16, row: u16) -> Position {
        let area = self.area;
        Position::new(
            column
                .saturating_sub(area.x)
                .min(area.width.saturating_sub(1)),
            row.saturating_sub(area.y)
                .min(area.height.saturating_sub(1)),
        )
    }

    fn toggle_at(&mut self, y: u16, messages: &[Message], highlighter: &Highlighter) {
        let row = y as usize + self.scroll as usize;
        let mut end = 0;
        let hit = self.layout.iter().position(|lines| {
            end += lines.iter().map(|(_, rows)| rows).sum::<usize>();
            row < end
        });
        let Some(index) = hit else {
            return;
        };
        let Some(msg @ (Message::ToolOutput(_) | Message::Thinking(_))) = messages.get(index)
        else {
            return;
        };
        if !self.expanded.remove(&index) {
            self.expanded.insert(index);
        }
        let stale_rows: usize = self.layout[index].iter().map(|(_, rows)| rows).sum();
        self.layout[index] = self.layout_message(
            msg,
            index,
            0,
            highlighter,
            &mut highlighter.markdown_state(),
        );
        let new_rows: usize = self.layout[index].iter().map(|(_, rows)| rows).sum();
        self.total_rows = self.total_rows - stale_rows + new_rows;
    }

    pub fn scroll_to_message(&mut self, index: usize) {
        self.scroll_to = Some(index);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.follow = true;
        self.scroll_to = None;
    }

    fn sync(
        &mut self,
        messages: &[Message],
        width: u16,
        rewind: Option<usize>,
        highlighter: &Highlighter,
    ) {
        let rewind_changed = self.rewind != rewind;
        self.rewind = rewind;
        let diffs = messages
            .iter()
            .filter(|msg| matches!(msg, Message::ToolCall(call) if call.diff.is_some()))
            .count();
        let unchanged = width == self.width && !rewind_changed && diffs == self.diffs;
        self.diffs = diffs;
        let stable = unchanged && messages.len() == self.layout.len();
        let keep = if unchanged && messages.len() > self.layout.len() {
            self.layout.len().saturating_sub(1)
        } else {
            0
        };
        if messages.len() != self.layout.len() {
            self.follow = true;
        }
        self.width = width;
        let tail = messages.last().map(source_text).unwrap_or_default();
        if stable && tail.starts_with(&self.tail_text) {
            if let Some(msg) = messages.last()
                && tail.len() > self.tail_text.len()
            {
                self.grow_tail(msg, messages.len() - 1, highlighter);
            }
            return;
        }
        self.layout.truncate(keep);
        for (index, msg) in messages.iter().enumerate().skip(keep) {
            let mut state = highlighter.markdown_state();
            self.layout
                .push(self.layout_message(msg, index, 0, highlighter, &mut state));
            self.tail_state = Some(state);
        }
        self.total_rows = self.layout.iter().flatten().map(|(_, rows)| *rows).sum();
        self.tail_text = tail.to_string();
    }

    fn grow_tail(&mut self, msg: &Message, index: usize, highlighter: &Highlighter) {
        let appendable = match msg {
            Message::Chat(_) => true,
            Message::Thinking(_) => self.expanded.contains(&index),
            _ => false,
        };
        let from = if appendable {
            self.tail_text.rfind('\n').map_or(0, |i| i + 1)
        } else {
            0
        };
        let mut state = match self.tail_state.take() {
            Some(state) if from > 0 => state,
            _ => highlighter.markdown_state(),
        };
        let fresh = self.layout_message(msg, index, from, highlighter, &mut state);
        self.tail_state = Some(state);
        let lines = &mut self.layout[index];
        let stale_rows: usize = lines.iter().map(|(_, rows)| rows).sum();
        let stale = if from == 0 { lines.len() } else { 2 };
        lines.truncate(lines.len().saturating_sub(stale));
        lines.extend(fresh);
        let new_rows: usize = lines.iter().map(|(_, rows)| rows).sum();
        self.total_rows = self.total_rows - stale_rows + new_rows;
        self.tail_text
            .push_str(&source_text(msg)[self.tail_text.len()..]);
    }

    fn layout_message(
        &self,
        msg: &Message,
        index: usize,
        from: usize,
        highlighter: &Highlighter,
        state: &mut MarkdownState,
    ) -> Vec<(Line<'static>, usize)> {
        let dimmed = self.rewind.is_some_and(|r| index >= r);
        let mut lines: Vec<(Line<'static>, usize)> = message_lines(
            msg,
            self.expanded.contains(&index),
            from,
            dimmed,
            highlighter,
            state,
        )
        .into_iter()
        .map(|line| {
            let rows = Paragraph::new(line.clone())
                .wrap(Wrap { trim: false })
                .line_count(self.width.max(1));
            (line, rows)
        })
        .collect();
        if dimmed && from == 0 && self.rewind == Some(index) {
            let divider = Line::styled(
                "— rewound: Enter overwrites from here —",
                Style::default().fg(Color::DarkGray),
            );
            let rows = Paragraph::new(divider.clone())
                .wrap(Wrap { trim: false })
                .line_count(self.width.max(1));
            lines.insert(0, (divider, rows));
        }
        lines
    }
}

pub struct Conversation<'a> {
    pub messages: &'a [Message],
    pub rewind: Option<usize>,
    pub highlighter: &'a Highlighter,
}

#[derive(Clone, Copy)]
struct Selection {
    anchor: Position,
    focus: Position,
}

impl Selection {
    fn text(&self, rows: &[String]) -> String {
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
