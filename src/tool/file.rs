use std::io;
use std::path::Path;

use serde::Deserialize;
use tokio::io::AsyncReadExt;
use umbra_macros::Tool as ToolDerive;

const MAX_FILE_BYTES: usize = 1024 * 1024;

fn invalid_input(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

async fn write_creating_parents(path: &str, content: &str) -> io::Result<()> {
    if let Some(parent) = Path::new(path).parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(path, content).await
}

async fn replace_unique(path: &str, old: &str, new: &str) -> io::Result<()> {
    if old.is_empty() {
        return Err(invalid_input("old_string is empty"));
    }
    let text = tokio::fs::read_to_string(path).await?;
    match text.matches(old).count() {
        0 => Err(invalid_input("old_string not found")),
        1 => tokio::fs::write(path, text.replacen(old, new, 1)).await,
        n => Err(invalid_input(format!(
            "old_string matches {n} times; include more surrounding text so it matches once"
        ))),
    }
}

async fn read_capped(path: &str) -> io::Result<String> {
    if !tokio::fs::metadata(path).await?.is_file() {
        return Err(invalid_input("not a file"));
    }
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await?
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    let truncated = bytes.len() > MAX_FILE_BYTES;
    bytes.truncate(MAX_FILE_BYTES);
    if let Err(e) = std::str::from_utf8(&bytes)
        && truncated
        && e.error_len().is_none()
    {
        bytes.truncate(e.valid_up_to());
    }
    let mut text =
        String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if truncated {
        text.push_str(&format!("\n… (truncated at {MAX_FILE_BYTES} bytes)"));
    }
    Ok(text)
}

/// Open a file when given a full path and return its contents.
#[derive(Deserialize, ToolDerive)]
pub struct OpenFile {
    /// Full path of the file to open.
    path: String,
}

impl OpenFile {
    async fn run(self) -> Result<String, String> {
        read_capped(&self.path)
            .await
            .map_err(|e| format!("could not read '{}': {e}", self.path))
    }
}

/// Create a file, or replace the whole contents of an existing one. Missing parent directories are created.
#[derive(Deserialize, ToolDerive)]
#[tool(approval)]
pub struct WriteFile {
    /// Full path of the file to write.
    path: String,
    /// Complete new contents of the file.
    content: String,
}

impl WriteFile {
    async fn run(self) -> Result<String, String> {
        write_creating_parents(&self.path, &self.content)
            .await
            .map(|()| format!("wrote {} bytes to '{}'", self.content.len(), self.path))
            .map_err(|e| format!("could not write '{}': {e}", self.path))
    }
}

/// Replace one exact occurrence of old_string with new_string in an existing file. Fails unless old_string matches exactly once.
#[derive(Deserialize, ToolDerive)]
#[tool(approval)]
pub struct EditFile {
    /// Full path of the file to edit.
    path: String,
    /// Exact text to replace, with enough context to be unique.
    old_string: String,
    /// Text to put in its place.
    new_string: String,
}

impl EditFile {
    async fn run(self) -> Result<String, String> {
        replace_unique(&self.path, &self.old_string, &self.new_string)
            .await
            .map(|()| format!("edited '{}'", self.path))
            .map_err(|e| format!("could not edit '{}': {e}", self.path))
    }
}
