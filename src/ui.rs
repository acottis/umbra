use std::borrow::Cow;
use std::collections::HashSet;
use std::io;

use crate::chat::{Image, Message, Role};
use crossterm::clipboard::CopyToClipboard;
use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use crossterm::execute;
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Position, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph, Widget, Wrap},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const WHEEL_LINES: u16 = 3;
const INPUT_BORDER_ROWS: u16 = 2;
const SELECT_BG: Color = Color::DarkGray;
const CLIPBOARD_LIMIT: usize = 32 * 1024;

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

fn source_text(msg: &Message) -> &str {
    match msg {
        Message::Chat(m) => &m.text,
        Message::Thinking(t) => &t.text,
        Message::ToolCall(call) => &call.arguments,
        Message::ToolOutput(out) => &out.output,
        Message::Notice(text) => text,
        Message::Error(text) => text,
    }
}

fn human_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn chip_text(image: &Image) -> String {
    format!("🖼 {} ({})", image.mime, human_size(image.data.len()))
}

fn chip_lines(images: &[Image]) -> Vec<Line<'static>> {
    images
        .iter()
        .map(|image| {
            Line::from(Span::styled(
                chip_text(image),
                Style::default().fg(Color::Magenta),
            ))
        })
        .collect()
}

fn message_lines(msg: &Message, expanded: bool, from: usize, dimmed: bool) -> Vec<Line<'static>> {
    let plain = Style::default();
    let dim = plain.fg(Color::DarkGray);
    let tool = plain.fg(Color::Magenta).bold();
    let collapsible = |text| {
        if expanded {
            Cow::Borrowed(text)
        } else {
            collapsed_preview(text)
        }
    };
    let (label, label_style, body_style, body) = match msg {
        Message::Chat(m) if m.role == Role::Developer => return Vec::new(),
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
        Message::ToolCall(call) => (
            "tool: ",
            tool,
            plain,
            Cow::Owned(format!("{} {}", call.name, call.arguments)),
        ),
        Message::ToolOutput(out) => ("tool result: ", tool, plain, collapsible(&out.output)),
        Message::Notice(text) => ("notice: ", dim, dim, Cow::Borrowed(text.as_str())),
    };
    let (label_style, body_style) = if dimmed {
        (dim, dim)
    } else {
        (label_style, body_style)
    };
    let mut lines: Vec<Line> = body[from..]
        .split('\n')
        .map(|row| Line::from(bold_spans(row, body_style)))
        .collect();
    if from == 0 {
        lines[0].spans.insert(0, Span::styled(label, label_style));
        if let Message::Chat(m) = msg
            && !m.images.is_empty()
        {
            lines.splice(1..1, chip_lines(&m.images));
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
    width: u16,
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

impl ConversationView {
    fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        messages: &[Message],
        rewind: Option<usize>,
    ) {
        self.area = area;
        self.sync(messages, area.width, rewind);
        self.clamp_scroll(area.height);
        if let Some(index) = self.scroll_to.take() {
            let offset: usize = self
                .layout
                .iter()
                .take(index)
                .flatten()
                .map(|(_, rows)| *rows)
                .sum();
            self.scroll = offset.min(self.scroll_max as usize) as u16;
            self.follow = false;
        }
        self.render_lines(area, frame.buffer_mut());
        self.selection_rows = match &self.selection {
            Some(selection) => {
                let rows = extract_rows(frame.buffer_mut(), area);
                highlight_selection(frame.buffer_mut(), area, selection, &rows);
                rows
            }
            None => Vec::new(),
        };
    }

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

    pub fn on_mouse(&mut self, mouse: MouseEvent, messages: &[Message]) -> bool {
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
                    self.toggle_at(pos.y, messages);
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

    fn toggle_at(&mut self, y: u16, messages: &[Message]) {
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
        self.layout[index] = self.layout_message(msg, index, 0);
        let new_rows: usize = self.layout[index].iter().map(|(_, rows)| rows).sum();
        self.total_rows = self.total_rows - stale_rows + new_rows;
    }

    pub fn scroll_to_message(&mut self, index: usize) {
        self.scroll_to = Some(index);
    }

    pub fn to_bottom(&mut self) {
        self.follow = true;
        self.scroll_to = None;
    }

    fn sync(&mut self, messages: &[Message], width: u16, rewind: Option<usize>) {
        let rewind_changed = self.rewind != rewind;
        self.rewind = rewind;
        let stable = width == self.width && messages.len() == self.layout.len() && !rewind_changed;
        if messages.len() != self.layout.len() {
            self.follow = true;
        }
        self.width = width;
        let tail = messages.last().map_or("", source_text);
        if stable && tail.starts_with(&self.tail_text) {
            if let Some(msg) = messages.last()
                && tail.len() > self.tail_text.len()
            {
                self.grow_tail(msg, messages.len() - 1);
            }
            return;
        }
        self.layout.clear();
        for (index, msg) in messages.iter().enumerate() {
            self.layout.push(self.layout_message(msg, index, 0));
        }
        self.total_rows = self.layout.iter().flatten().map(|(_, rows)| *rows).sum();
        self.tail_text = tail.to_string();
    }

    fn grow_tail(&mut self, msg: &Message, index: usize) {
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
        let fresh = self.layout_message(msg, index, from);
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
    ) -> Vec<(Line<'static>, usize)> {
        let dimmed = self.rewind.is_some_and(|r| index >= r);
        let mut lines: Vec<(Line<'static>, usize)> =
            message_lines(msg, self.expanded.contains(&index), from, dimmed)
                .into_iter()
                .map(|line| {
                    let rows = Paragraph::new(line.clone())
                        .wrap(Wrap { trim: true })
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
                .wrap(Wrap { trim: true })
                .line_count(self.width.max(1));
            lines.insert(0, (divider, rows));
        }
        lines
    }
}

pub struct TabInfo {
    pub title: String,
    pub streaming: bool,
}

pub struct Screen<'a> {
    pub messages: &'a [Message],
    pub input: &'a str,
    pub cursor: usize,
    pub pending: &'a [Image],
    pub quit_pending: bool,
    pub rewind: Option<usize>,
    pub popup: Option<(&'a [String], usize)>,
    pub tabs: Vec<TabInfo>,
    pub active: usize,
}

pub fn draw(frame: &mut Frame, view: &mut ConversationView, screen: Screen) {
    let inner = frame.area();
    let input_width = inner.width.saturating_sub(2) as usize;
    let terminal_height = inner.height.max(3);
    let rows = input_rows(screen.input, input_width)
        .max(1)
        .min(terminal_height as usize) as u16;
    let chips = screen.pending.len() as u16;
    let input_height = (rows + chips + INPUT_BORDER_ROWS).min(terminal_height);
    let [tab_area, conv_area, input_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(input_height),
    ])
    .areas(inner);
    draw_tabs(frame, tab_area, &screen.tabs, screen.active);

    view.render(frame, conv_area, screen.messages, screen.rewind);
    if let Some((items, selected)) = screen.popup {
        draw_popup(frame, conv_area, items, selected);
    }

    let input_block = if screen.quit_pending {
        Block::bordered().title(" (press ctrl+c again to quit) ")
    } else if view.has_selection() {
        Block::bordered().title(" (y or right-click: copy, esc: clear) ")
    } else if screen.rewind.is_some() {
        Block::bordered().title(" (rewound — Enter to overwrite, Esc to cancel) ")
    } else {
        Block::bordered()
    };
    frame.render_widget(&input_block, input_area);
    let input_inner = input_block.inner(input_area);
    if input_inner.width == 0 || input_inner.height == 0 {
        return;
    }

    let chip_area = Rect {
        x: input_inner.x,
        y: input_inner.y,
        width: input_inner.width,
        height: chips,
    };
    let text_area = Rect {
        x: input_inner.x,
        y: input_inner.y + chips,
        width: input_inner.width,
        height: input_inner.height - chips.min(input_inner.height),
    };
    if chips > 0 {
        frame.render_widget(Paragraph::new(chip_lines(screen.pending)), chip_area);
    }
    let (input_lines, cursor_row, cursor_col) = input_view(
        screen.input,
        screen.cursor,
        text_area.width as usize,
        text_area.height as usize,
    );
    frame.render_widget(Paragraph::new(input_lines), text_area);
    frame.set_cursor_position(Position::new(
        text_area.x + cursor_col,
        text_area.y + cursor_row,
    ));
}

fn draw_tabs(frame: &mut Frame, area: Rect, tabs: &[TabInfo], active: usize) {
    let spans: Vec<Span<'static>> = tabs
        .iter()
        .enumerate()
        .map(|(i, tab)| {
            let style = if i == active {
                Style::default().bg(Color::DarkGray).bold()
            } else {
                Style::default()
            };
            Span::styled(
                format!(
                    " {}: {}{} ",
                    i + 1,
                    tab.title,
                    if tab.streaming { " ●" } else { "" }
                ),
                style,
            )
        })
        .chain([Span::styled(" + ", Style::default())])
        .collect();
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_popup(frame: &mut Frame, conv_area: Rect, items: &[String], selected: usize) {
    let cap = items.len().min(conv_area.height.saturating_sub(2) as usize);
    if cap == 0 {
        return;
    }
    let start = (selected + 1).saturating_sub(cap);
    let visible = &items[start..start + cap];
    let width = visible
        .iter()
        .map(|m| m.width() + 4)
        .max()
        .expect("visible is non-empty")
        .min(conv_area.width as usize) as u16;
    let height = (cap + 2) as u16;
    let area = Rect {
        x: conv_area.x,
        y: conv_area.bottom().saturating_sub(height),
        width,
        height,
    };
    let lines: Vec<Line> = visible
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let style = if start + i == selected {
                Style::default().bg(Color::DarkGray).bold()
            } else {
                Style::default()
            };
            Line::styled(format!(" {m} "), style)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).block(Block::bordered()), area);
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

fn input_rows(input: &str, width: usize) -> usize {
    input
        .split('\n')
        .map(|l| wrap_segments(l, width).len())
        .sum()
}

fn input_view(
    input: &str,
    cursor: usize,
    avail_w: usize,
    avail_h: usize,
) -> (Vec<Line<'_>>, u16, u16) {
    let avail_h = avail_h.max(1);
    let mut rows = Vec::new();
    let (mut cursor_row, mut cursor_col) = (0, 0);
    let mut line_start = 0;
    for line in input.split('\n') {
        let segs = wrap_segments(line, avail_w);
        if (line_start..=line_start + line.len()).contains(&cursor) {
            let at = cursor - line_start;
            let seg = segs
                .iter()
                .position(|&(_, end)| at < end)
                .unwrap_or(segs.len() - 1);
            cursor_row = rows.len() + seg;
            cursor_col = line[segs[seg].0..at].width();
        }
        rows.extend(segs.into_iter().map(|(s, e)| Line::from(&line[s..e])));
        line_start += line.len() + 1;
    }
    let top = rows.len().saturating_sub(avail_h).min(cursor_row);
    let rows = rows.into_iter().skip(top).take(avail_h).collect();
    let cursor_col = cursor_col.min(avail_w.saturating_sub(1));
    (rows, (cursor_row - top) as u16, cursor_col as u16)
}
