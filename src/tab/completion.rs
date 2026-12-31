use super::command::{ArgSource, SPECS, find_spec};
use super::input::InputEditor;
use crate::paths::home_dir;

pub struct Completion {
    word_start: usize,
    pub matches: Vec<String>,
    pub selected: usize,
    append_space: bool,
}

#[derive(Default)]
pub struct Completer {
    current: Option<Completion>,
    head: Option<String>,
    dismissed: Option<String>,
}

impl Completer {
    pub fn refresh<'a>(
        &mut self,
        input: &InputEditor,
        candidates: impl Fn(ArgSource) -> Vec<&'a str>,
    ) {
        let head = input.head();
        if input.history_mode() || self.dismissed.as_deref() == Some(head) {
            self.current = None;
            self.head = None;
            return;
        }
        self.dismissed = None;
        if self.head.as_deref() == Some(head) {
            return;
        }
        self.current = compute(input, candidates);
        self.head = Some(head.to_string());
    }

    pub fn current(&self) -> Option<&Completion> {
        self.current.as_ref()
    }

    pub fn dismiss(&mut self, head: &str) {
        self.dismissed = Some(head.to_string());
        self.current = None;
        self.head = None;
    }

    pub fn cycle(&mut self, delta: isize) {
        let Some(completion) = &mut self.current else {
            return;
        };
        let len = completion.matches.len() as isize;
        completion.selected = (completion.selected as isize + delta).rem_euclid(len) as usize;
    }

    pub fn accept(&mut self, input: &mut InputEditor) -> bool {
        let Some(completion) = self.current.take() else {
            return false;
        };
        let selected = &completion.matches[completion.selected];
        let unchanged = !completion.append_space
            && input.head()[completion.word_start..].eq_ignore_ascii_case(selected);
        input.replace_word(completion.word_start, selected);
        if completion.append_space {
            input.insert_char(' ');
        }
        if unchanged {
            self.dismissed = Some(input.head().to_string());
        }
        self.head = None;
        completion.append_space
    }
}

fn compute<'a>(
    input: &InputEditor,
    candidates: impl Fn(ArgSource) -> Vec<&'a str>,
) -> Option<Completion> {
    let head = input.head();
    let line_start = head.rfind('\n').map_or(0, |i| i + 1);
    let line = &head[line_start..];
    let local_word_start = line.rfind(char::is_whitespace).map_or(0, |i| i + 1);
    let word_start = line_start + local_word_start;
    if let Some(path) = line[local_word_start..].strip_prefix('@') {
        return complete_path(word_start, path);
    }
    let needle = line[local_word_start..].to_lowercase();
    let words: Vec<&str> = line[..local_word_start].split_whitespace().collect();
    let command = words.first().copied();
    let mut candidates: Vec<&str> = match command {
        None if !needle.starts_with('/') => return None,
        None => SPECS.iter().map(|spec| spec.name).collect(),
        Some(name) => find_spec(name)
            .map_or(&[][..], |spec| spec.args)
            .get(words.len() - 1)
            .map_or_else(Vec::new, |source| candidates(*source)),
    };
    candidates.sort();
    let matches: Vec<String> = candidates
        .into_iter()
        .filter(|candidate| candidate.to_lowercase().starts_with(&needle))
        .map(String::from)
        .collect();
    if matches.is_empty() {
        return None;
    }
    let selected = matches
        .iter()
        .position(|m| m.to_lowercase() == needle)
        .unwrap_or(0);
    let chosen = &matches[selected];
    let append_space = find_spec(command.unwrap_or(chosen))
        .map_or(&[][..], |spec| spec.args)
        .get(words.len())
        .is_some();
    Some(Completion {
        word_start,
        matches,
        selected,
        append_space,
    })
}

fn complete_path(word_start: usize, path: &str) -> Option<Completion> {
    let expanded;
    let path = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            expanded = format!("{}{rest}", home_dir()?.display());
            &expanded
        }
        _ => path,
    };
    let (dir, prefix) = path.split_at(path.rfind('/').map_or(0, |i| i + 1));
    let needle = prefix.to_lowercase();
    let entries = std::fs::read_dir(if dir.is_empty() { "." } else { dir }).ok()?;
    let mut matches: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !needle.starts_with('.') {
                return None;
            }
            if !name.to_lowercase().starts_with(&needle) {
                return None;
            }
            let slash = if entry.path().is_dir() { "/" } else { "" };
            Some(format!("@{dir}{name}{slash}"))
        })
        .collect();
    if matches.is_empty() {
        return None;
    }
    matches.sort();
    let selected = matches
        .iter()
        .position(|m| m[1..].eq_ignore_ascii_case(path))
        .unwrap_or(0);
    Some(Completion {
        word_start,
        matches,
        selected,
        append_space: false,
    })
}
