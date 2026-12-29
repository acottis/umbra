mod datetime;
mod fetch;
mod file;
#[cfg(windows)]
mod powershell;
#[cfg(not(windows))]
mod shell;

pub use datetime::CurrentDateTime;
pub use fetch::{Fetch, http_client};
pub use file::{DeleteFile, EditFile, OpenFile, WriteFile};
#[cfg(windows)]
pub use powershell::Powershell;
#[cfg(not(windows))]
pub use shell::ShellCommand;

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
