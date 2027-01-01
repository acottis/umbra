mod mocha;

use std::path::Path;

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use syntect::{
    highlighting::{FontStyle, HighlightIterator, HighlightState, Highlighter as Styler, Theme},
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

pub type CodeState = (ParseState, HighlightState);

#[derive(Clone)]
pub struct MarkdownState {
    markdown: CodeState,
    code: Option<CodeState>,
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

    pub fn code_lines(&self, extension: &str, text: &str) -> Vec<Line<'static>> {
        self.highlight_rows(&mut self.extension_state(extension), text)
            .into_iter()
            .map(Line::from)
            .collect()
    }

    pub fn json_spans(&self, text: &str) -> Vec<Span<'static>> {
        self.highlight_rows(&mut self.extension_state("json"), text)
            .into_iter()
            .flatten()
            .collect()
    }

    fn highlight_rows(&self, state: &mut CodeState, text: &str) -> Vec<Vec<Span<'static>>> {
        LinesWithEndings::from(text)
            .map(|row| self.code_spans(state, row))
            .collect()
    }

    pub fn markdown_state(&self) -> MarkdownState {
        MarkdownState {
            markdown: self.extension_state("md"),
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
        let code = match (&mut state.code, fence) {
            (Some(code), None) => code,
            _ => &mut state.markdown,
        };
        let line = Line::from(self.code_spans(code, row));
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

    pub fn code_state(&self, path: &str) -> CodeState {
        let extension = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        self.extension_state(extension)
    }

    fn extension_state(&self, extension: &str) -> CodeState {
        let syntax = self
            .syntaxes
            .find_syntax_by_extension(extension)
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());
        self.syntax_state(syntax)
    }

    pub fn code_spans(&self, (parse, highlight): &mut CodeState, row: &str) -> Vec<Span<'static>> {
        match parse.parse_line(row, &self.syntaxes) {
            Ok(ops) => HighlightIterator::new(highlight, &ops, row, &Styler::new(&self.theme))
                .map(|(style, piece)| (style, piece.trim_end_matches('\n')))
                .filter(|(_, piece)| !piece.is_empty())
                .map(|(style, piece)| Span::styled(piece.to_owned(), convert(style)))
                .collect(),
            Err(_) => vec![Span::raw(row.trim_end_matches('\n').to_owned())],
        }
    }

    fn syntax_state(&self, syntax: &SyntaxReference) -> CodeState {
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
