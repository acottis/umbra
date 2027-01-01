#[derive(Clone, Copy)]
pub enum ArgSource {
    Skills,
    Efforts,
    Models,
    Sessions,
}

pub enum Command {
    Quit,
    Close,
    Clear,
    Plan,
    Skills,
    ActivateSkill(Option<String>),
    Effort(Option<String>),
    Model(Option<String>),
    Save(Option<String>),
    Load(Option<String>),
    Shell { command: String, send: bool },
}

pub struct Spec {
    pub name: &'static str,
    pub args: &'static [ArgSource],
    build: fn(Option<String>) -> Command,
}

const fn spec(
    name: &'static str,
    args: &'static [ArgSource],
    build: fn(Option<String>) -> Command,
) -> Spec {
    Spec { name, args, build }
}

pub const SPECS: &[Spec] = &[
    spec("/quit", &[], |_| Command::Quit),
    spec("/close", &[], |_| Command::Close),
    spec("/new", &[], |_| Command::Clear),
    spec("/clear", &[], |_| Command::Clear),
    spec("/plan", &[], |_| Command::Plan),
    spec("/skills", &[], |_| Command::Skills),
    spec("/skill", &[ArgSource::Skills], Command::ActivateSkill),
    spec("/effort", &[ArgSource::Efforts], Command::Effort),
    spec("/model", &[ArgSource::Models], Command::Model),
    spec("/save", &[ArgSource::Sessions], Command::Save),
    spec("/load", &[ArgSource::Sessions], Command::Load),
];

pub fn find_spec(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.name == name)
}

pub fn parse(text: &str) -> Option<Command> {
    if let Some(rest) = text.strip_prefix('!') {
        let (send, rest) = match rest.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let command = rest.trim().to_string();
        return (!command.is_empty()).then_some(Command::Shell { command, send });
    }
    let mut words = text.split_whitespace();
    let spec = find_spec(words.next()?)?;
    Some((spec.build)(words.next().map(String::from)))
}
