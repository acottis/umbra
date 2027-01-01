use crate::chat::Image;
use crate::ui::chip_lines;
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Color,
    text::Line,
    widgets::{Block, Paragraph, StatefulWidget, Widget},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const INPUT_BORDER_ROWS: u16 = 2;

pub struct InputBox<'a> {
    pub text: &'a str,
    pub cursor: usize,
    pub pending: &'a [Image],
    pub quit_pending: bool,
    pub rewind: Option<usize>,
    pub has_selection: bool,
    pub mode: &'a str,
    pub color: Color,
    pub model: &'a str,
    pub effort: &'a str,
}

#[derive(Default)]
pub struct InputBoxState {
    pub cursor: Option<Position>,
}

impl InputBox<'_> {
    pub fn height(&self, width: usize, max_height: u16) -> u16 {
        let rows = input_rows(self.text, width).max(1).min(max_height as usize) as u16;
        let chips = self.pending.len() as u16;
        (rows + chips + INPUT_BORDER_ROWS).min(max_height)
    }

    fn block(&self) -> Block<'static> {
        let title = if self.quit_pending {
            Some(" (press ctrl+c again to quit) ")
        } else if self.has_selection {
            Some(" (y or right-click: copy, esc: clear) ")
        } else if self.rewind.is_some() {
            Some(" (rewound — Enter to overwrite, Esc to cancel) ")
        } else {
            None
        };
        let mut block = super::bordered_yellow();
        if let Some(title) = title {
            block = block.title(title);
        }
        block.title_top(super::status_title(
            self.mode,
            self.color,
            self.model,
            self.effort,
        ))
    }
}

impl StatefulWidget for &InputBox<'_> {
    type State = InputBoxState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut InputBoxState) {
        let block = self.block();
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.width == 0 || inner.height == 0 {
            state.cursor = None;
            return;
        }
        let chips = self.pending.len() as u16;
        if chips > 0 {
            Paragraph::new(chip_lines(self.pending))
                .render(Rect::new(inner.x, inner.y, inner.width, chips), buf);
        }
        let text_area = Rect::new(
            inner.x,
            inner.y + chips,
            inner.width,
            inner.height.saturating_sub(chips),
        );
        if text_area.width == 0 || text_area.height == 0 {
            state.cursor = None;
            return;
        }
        let (input_lines, row, col) = input_view(
            self.text,
            self.cursor,
            text_area.width as usize,
            text_area.height as usize,
        );
        Paragraph::new(input_lines).render(text_area, buf);
        state.cursor = Some(Position::new(text_area.x + col, text_area.y + row));
    }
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
            let break_at = space_at.filter(|&sb| sb > seg_start).unwrap_or(byte);
            segs.push((seg_start, break_at));
            seg_start = break_at;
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
