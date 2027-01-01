use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use similar::{ChangeTag, TextDiff};

use super::highlight::{CodeState, Highlighter};

const ADDED: Color = Color::Rgb(0x39, 0x45, 0x45);
const ADDED_WORD: Color = Color::Rgb(0x54, 0x6d, 0x5c);
const REMOVED: Color = Color::Rgb(0x49, 0x34, 0x46);
const REMOVED_WORD: Color = Color::Rgb(0x73, 0x4a, 0x5f);

pub fn diff_lines(diff: &str, highlighter: &Highlighter) -> Vec<Line<'static>> {
    let diff = diff.replace('\t', "    ");
    let path = diff
        .lines()
        .find_map(|row| row.strip_prefix("+++ "))
        .unwrap_or_default();
    let mut state = highlighter.code_state(path);
    let mut lines = Vec::new();
    let mut in_hunk = false;
    let mut old = String::new();
    let mut new = String::new();
    for row in diff.lines() {
        if in_hunk && (row.starts_with('-') || row.starts_with('+')) {
            let side = if row.starts_with('-') {
                &mut old
            } else {
                &mut new
            };
            side.push_str(&row[1..]);
            side.push('\n');
            continue;
        }
        lines.extend(changed_lines(&old, &new, highlighter, &mut state));
        old.clear();
        new.clear();
        in_hunk |= row.starts_with('@');
        match row.strip_prefix(' ').filter(|_| in_hunk) {
            Some(text) => {
                let mut spans = vec![Span::raw(" ")];
                spans.extend(highlighter.code_spans(&mut state, &format!("{text}\n")));
                lines.push(Line::from(spans));
            }
            None => lines.push(Line::styled(
                row.to_owned(),
                Style::default().fg(Color::DarkGray),
            )),
        }
    }
    lines.extend(changed_lines(&old, &new, highlighter, &mut state));
    lines
}

fn changed_lines(
    old: &str,
    new: &str,
    highlighter: &Highlighter,
    state: &mut CodeState,
) -> Vec<Line<'static>> {
    TextDiff::from_lines(old, new)
        .iter_all_inline_changes()
        .map(|change| {
            let (sign, sign_fg, row_bg, word_bg) = match change.tag() {
                ChangeTag::Delete => ("-", Color::Red, REMOVED, REMOVED_WORD),
                ChangeTag::Insert => ("+", Color::Green, ADDED, ADDED_WORD),
                ChangeTag::Equal => (" ", Color::Reset, Color::Reset, Color::Reset),
            };
            let mut row = String::new();
            let mut emphasis = Vec::new();
            for (emphasized, text) in change.iter_strings_lossy() {
                row.push_str(&text);
                emphasis.resize(row.len(), emphasized);
            }
            let mut spans = vec![Span::styled(sign, Style::default().fg(sign_fg).bg(row_bg))];
            let mut at = 0;
            for span in highlighter.code_spans(state, &row) {
                let mut piece = span.content.as_ref();
                for run in emphasis[at..at + piece.len()].chunk_by(|a, b| a == b) {
                    let (text, rest) = piece.split_at(run.len());
                    let bg = if run[0] { word_bg } else { row_bg };
                    spans.push(Span::styled(text.to_owned(), span.style.bg(bg)));
                    piece = rest;
                }
                at += span.content.len();
            }
            Line::from(spans)
        })
        .collect()
}
