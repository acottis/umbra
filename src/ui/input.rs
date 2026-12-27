use crate::chat::Image;
use crate::ui::chip_lines;
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    text::Line,
    widgets::{Block, Paragraph, Widget},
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
}

impl InputBox<'_> {
    pub fn height(&self, width: usize, max_height: u16) -> u16 {
        let rows = input_rows(self.text, width)
            .max(1)
            .min(max_height as usize) as u16;
        let chips = self.pending.len() as u16;
        (rows + chips + INPUT_BORDER_ROWS).min(max_height)
    }

    fn block(&self) -> Block<'static> {
        if self.quit_pending {
            Block::bordered().title(" (press ctrl+c again to quit) ")
        } else if self.has_selection {
            Block::bordered().title(" (y or right-click: copy, esc: clear) ")
        } else if self.rewind.is_some() {
            Block::bordered().title(" (rewound — Enter to overwrite, Esc to cancel) ")
        } else {
            Block::bordered()
        }
    }

    fn text_area(&self, area: Rect) -> Rect {
        let inner = self.block().inner(area);
        Rect {
            x: inner.x,
            y: inner.y + self.pending.len() as u16,
            width: inner.width,
            height: inner.height.saturating_sub(self.pending.len() as u16),
        }
    }

    pub fn cursor_position(&self, area: Rect) -> Option<Position> {
        let text_area = self.text_area(area);
        if text_area.width == 0 || text_area.height == 0 {
            return None;
        }
        let (_, row, col) = input_view(
            self.text,
            self.cursor,
            text_area.width as usize,
            text_area.height as usize,
        );
        Some(Position::new(text_area.x + col, text_area.y + row))
    }
}

impl Widget for &InputBox<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.block().render(area, buf);
        let inner = self.block().inner(area);
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let chips = self.pending.len() as u16;
        if chips > 0 {
            Paragraph::new(chip_lines(self.pending)).render(
                Rect {
                    x: inner.x,
                    y: inner.y,
                    width: inner.width,
                    height: chips,
                },
                buf,
            );
        }
        let text_area = self.text_area(area);
        let (input_lines, _, _) = input_view(
            self.text,
            self.cursor,
            text_area.width as usize,
            text_area.height as usize,
        );
        Paragraph::new(input_lines).render(text_area, buf);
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
