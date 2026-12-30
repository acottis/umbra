mod mocha;

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, HighlightIterator, HighlightState, Highlighter as Styler, Theme},
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

#[derive(Clone)]
pub struct MarkdownState {
    markdown: (ParseState, HighlightState),
    code: Option<(ParseState, HighlightState)>,
    fenced: bool,
}

pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
}

impl Highlighter {
    pub fn new() -> Self {
        Self {
            syntaxes: SyntaxSet::load_defaults_newlines(),
            theme: mocha::theme(),
        }
    }

    pub fn json_spans(&self, text: &str) -> Vec<Span<'static>> {
        let syntax = self
            .syntaxes
            .find_syntax_by_extension("json")
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());
        let mut state = HighlightLines::new(syntax, &self.theme);
        LinesWithEndings::from(text)
            .flat_map(|row| match state.highlight_line(row, &self.syntaxes) {
                Ok(ranges) => ranges
                    .into_iter()
                    .map(|(style, piece)| Span::styled(piece.to_owned(), convert(style)))
                    .collect(),
                Err(_) => vec![Span::raw(row.to_owned())],
            })
            .collect()
    }

    pub fn markdown_state(&self) -> MarkdownState {
        let syntax = self
            .syntaxes
            .find_syntax_by_extension("md")
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());
        MarkdownState {
            markdown: self.syntax_state(syntax),
            code: None,
            fenced: false,
        }
    }

    pub fn markdown_lines(&self, state: &mut MarkdownState, text: &str) -> Vec<Line<'static>> {
        let mut lines: Vec<Line> = LinesWithEndings::from(text)
            .map(|row| {
                if row.ends_with('\n') {
                    self.markdown_line(state, row)
                } else {
                    self.markdown_line(&mut state.clone(), row)
                }
            })
            .collect();
        if text.is_empty() || text.ends_with('\n') {
            lines.push(Line::default());
        }
        lines
    }

    fn markdown_line(&self, state: &mut MarkdownState, row: &str) -> Line<'static> {
        let fence = row.trim_start().strip_prefix("```");
        let (parse, highlight) = match (&mut state.code, fence) {
            (Some(code), None) => code,
            _ => &mut state.markdown,
        };
        let text = row.trim_end_matches('\n');
        let line = match parse.parse_line(row, &self.syntaxes) {
            Ok(ops) => Line::from(
                HighlightIterator::new(highlight, &ops, row, &Styler::new(&self.theme))
                    .map(|(style, piece)| (style, piece.trim_end_matches('\n')))
                    .filter(|(_, piece)| !piece.is_empty())
                    .map(|(style, piece)| Span::styled(piece.to_owned(), convert(style)))
                    .collect::<Vec<_>>(),
            ),
            Err(_) => Line::raw(text.to_owned()),
        };
        if let Some(info) = fence {
            state.fenced = !state.fenced;
            state.code = self
                .syntaxes
                .find_syntax_by_token(info.trim())
                .filter(|_| state.fenced)
                .map(|syntax| self.syntax_state(syntax));
        }
        line
    }

    fn syntax_state(&self, syntax: &SyntaxReference) -> (ParseState, HighlightState) {
        (
            ParseState::new(syntax),
            HighlightState::new(&Styler::new(&self.theme), ScopeStack::new()),
        )
    }
}

fn convert(style: syntect::highlighting::Style) -> Style {
    let fg = style.foreground;
    let mut modifier = Modifier::empty();
    if style.font_style.contains(FontStyle::BOLD) {
        modifier |= Modifier::BOLD;
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        modifier |= Modifier::ITALIC;
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        modifier |= Modifier::UNDERLINED;
    }
    Style::default()
        .fg(Color::Rgb(fg.r, fg.g, fg.b))
        .add_modifier(modifier)
}
