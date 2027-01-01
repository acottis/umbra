mod ask;
mod command;
mod datetime;
mod fetch;
mod file;
#[cfg(windows)]
mod powershell;
#[cfg(not(windows))]
mod shell;

pub use ask::AskUser;
pub use command::run_command;
pub use datetime::CurrentDateTime;
pub use fetch::Fetch;
pub use file::{DeleteFile, EditFile, ReadFile, WriteFile};
#[cfg(windows)]
pub use powershell::Powershell as Shell;
#[cfg(not(windows))]
pub use shell::Shell;

#[derive(Default)]
pub enum Detail {
    #[default]
    None,
    Diff(String),
    Ask {
        question: String,
        options: Vec<String>,
    },
}

pub type Step = tools::Step<Detail>;
pub type Pending = tools::Pending<Detail>;
pub type ToolFuture = tools::ToolFuture<Detail>;
pub type ToolSpec = tools::ToolSpec<Detail>;
pub type Registry = tools::Registry<Detail>;

pub fn truncate(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[truncated]", &text[..end])
}
