mod ask;
mod datetime;
mod fetch;
mod file;
#[cfg(windows)]
mod powershell;
#[cfg(not(windows))]
mod shell;

use std::fmt::{self, Display, Formatter};

use tools::Output;

pub use ask::AskUser;
pub use datetime::CurrentDateTime;
pub use fetch::{Fetch, http_client};
pub use file::{DeleteFile, EditFile, OpenFile, WriteFile};
#[cfg(windows)]
pub use powershell::Powershell;
#[cfg(not(windows))]
pub use shell::ShellCommand;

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

pub struct CommandOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Display for CommandOutput {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "exit code: {}", self.code)?;
        if !self.stdout.is_empty() {
            write!(f, "\nstdout:\n{}", self.stdout)?;
        }
        if !self.stderr.is_empty() {
            write!(f, "\nstderr:\n{}", self.stderr)?;
        }
        Ok(())
    }
}

impl From<CommandOutput> for Output {
    fn from(output: CommandOutput) -> Self {
        output.to_string().into()
    }
}

impl CommandOutput {
    pub fn checked(self) -> Result<Self, String> {
        if self.code == 0 {
            Ok(self)
        } else {
            Err(self.to_string())
        }
    }
}
