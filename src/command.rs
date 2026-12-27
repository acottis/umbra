use crate::input::InputEditor;

#[derive(Clone, Copy)]
pub enum ArgSource {
    Skills,
    Efforts,
}

pub enum Command {
    Quit,
    Close,
    Clear,
    Skills,
    ActivateSkill(Option<String>),
    Reasoning(Option<String>),
}

struct Spec {
    name: &'static str,
    args: &'static [ArgSource],
    build: fn(Option<String>) -> Command,
}

const fn spec(
    name: &'static str,
    args: &'static [ArgSource],
    build: fn(Option<String>) -> Command,
) -> Spec {
    Spec { name, args, build }
}

const SPECS: &[Spec] = &[
    spec("/quit", &[], |_| Command::Quit),
    spec("/close", &[], |_| Command::Close),
    spec("/new", &[], |_| Command::Clear),
    spec("/clear", &[], |_| Command::Clear),
    spec("/skills", &[], |_| Command::Skills),
    spec("/skill", &[ArgSource::Skills], Command::ActivateSkill),
    spec("/reasoning", &[ArgSource::Efforts], Command::Reasoning),
];

fn find_spec(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.name == name)
}

fn arg_sources(name: &str) -> &'static [ArgSource] {
    find_spec(name).map_or(&[], |spec| spec.args)
}

pub fn parse(text: &str) -> Option<Command> {
    let mut words = text.split_whitespace();
    let spec = find_spec(words.next()?)?;
    Some((spec.build)(words.next().map(String::from)))
}

struct Completion {
    word_start: usize,
    matches: Vec<String>,
    selected: usize,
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
        if self.head.as_deref() == Some(head) {
            return;
        }
        let mut next = compute(input, candidates);
        if self.head.as_deref() == Some(head)
            && let (Some(next), Some(previous)) = (&mut next, &self.current)
            && next.matches == previous.matches
        {
            next.selected = previous.selected;
        }
        self.current = next;
        self.head = Some(head.to_string());
    }

    pub fn current(&self) -> Option<(&[String], usize)> {
        self.current
            .as_ref()
            .map(|completion| (completion.matches.as_slice(), completion.selected))
    }

    pub fn dismiss(&mut self, head: &str) {
        self.dismissed = Some(head.to_string());
        self.current = None;
    }

    pub fn cycle(&mut self, delta: isize) -> bool {
        let Some(completion) = &mut self.current else {
            return false;
        };
        let len = completion.matches.len() as isize;
        completion.selected = (completion.selected as isize + delta).rem_euclid(len) as usize;
        true
    }

    pub fn accept(&mut self, input: &mut InputEditor) {
        let Some(completion) = self.current.take() else {
            return;
        };
        input.replace_word(
            completion.word_start,
            &completion.matches[completion.selected],
        );
        if completion.append_space {
            input.insert_char(' ');
        }
        self.head = None;
    }
}

fn compute<'a>(
    input: &InputEditor,
    candidates: impl Fn(ArgSource) -> Vec<&'a str>,
) -> Option<Completion> {
    let head = input.head();
    let word_start = input.word_start();
    let needle = head[word_start..].to_lowercase();
    let words: Vec<&str> = head[..word_start].split_whitespace().collect();
    let command = words.first().copied();
    let mut candidates: Vec<&str> = match command {
        None if !needle.starts_with('/') => return None,
        None => SPECS.iter().map(|spec| spec.name).collect(),
        Some(name) => arg_sources(name)
            .get(words.len() - 1)
            .map_or_else(Vec::new, |source| candidates(*source)),
    };
    candidates.sort();
    let matches: Vec<String> = candidates
        .into_iter()
        .filter(|candidate| candidate.to_lowercase().starts_with(&needle))
        .map(String::from)
        .collect();
    let selected = matches
        .iter()
        .position(|m| m.to_lowercase() == needle)
        .unwrap_or(0);
    let chosen = matches.get(selected)?;
    let append_space = arg_sources(command.unwrap_or(chosen))
        .get(words.len())
        .is_some();
    Some(Completion {
        word_start,
        matches,
        selected,
        append_space,
    })
}
