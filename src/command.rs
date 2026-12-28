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
    spec("/skills", &[], |_| Command::Skills),
    spec("/skill", &[ArgSource::Skills], Command::ActivateSkill),
    spec("/reasoning", &[ArgSource::Efforts], Command::Reasoning),
];

fn find_spec(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.name == name)
}

pub fn parse(text: &str) -> Option<Command> {
    let mut words = text.split_whitespace();
    let spec = find_spec(words.next()?)?;
    Some((spec.build)(words.next().map(String::from)))
}
