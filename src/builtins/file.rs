use std::path::Path;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};
use tools::{Tool, ToolResult, ToolSchema};

/// Open a file when given a full path and return a window of its lines. Lines longer than 2000 characters are truncated.
#[derive(Deserialize, ToolSchema)]
pub struct OpenFile {
    /// Full path of the file to open.
    path: String,
    /// 1-based number of the first line to return. Defaults to 1.
    offset: Option<usize>,
    /// Maximum number of lines to return. Defaults to 2000.
    limit: Option<usize>,
}

impl Tool for OpenFile {
    type Ctx = ();

    async fn run(self, _ctx: &()) -> Result<ToolResult, String> {
        let file = tokio::fs::File::open(&self.path)
            .await
            .map_err(|e| format!("could not read '{}': {e}", self.path))?;
        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut seen = 0;
        let mut out = Vec::new();
        let mut total = 0;
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) => break,
                Ok(_) => {
                    if line.contains('\0') {
                        return Err(format!("could not read '{}': not a text file", self.path));
                    }
                    seen += 1;
                    if seen < self.offset.unwrap_or(1) {
                        continue;
                    }
                    if out.len() >= self.limit.unwrap_or(2000) {
                        break;
                    }
                    let line = line.strip_suffix('\n').unwrap_or(&line);
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    let mut capped: String = line.chars().take(2000).collect();
                    if capped.len() != line.len() {
                        capped.push('…');
                    }
                    if total + capped.len() > 1024 * 1024 {
                        break;
                    }
                    total += capped.len();
                    out.push(capped);
                }
                Err(e) => return Err(format!("could not read '{}': {e}", self.path)),
            }
        }
        Ok(ToolResult::text(out.join("\n")))
    }
}

/// Create a file, or replace the whole contents of an existing one. Missing parent directories are created.
#[derive(Deserialize, ToolSchema)]
#[tool(approval)]
pub struct WriteFile {
    /// Full path of the file to write.
    path: String,
    /// Complete new contents of the file.
    content: String,
}

impl Tool for WriteFile {
    type Ctx = ();

    async fn run(self, _ctx: &()) -> Result<ToolResult, String> {
        if let Some(parent) = Path::new(&self.path).parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("could not write '{}': {e}", self.path))?;
        }
        tokio::fs::write(&self.path, &self.content)
            .await
            .map(|()| {
                ToolResult::text(format!(
                    "wrote {} bytes to '{}'",
                    self.content.len(),
                    self.path
                ))
            })
            .map_err(|e| format!("could not write '{}': {e}", self.path))
    }
}

/// Replace one exact occurrence of old_string with new_string in an existing file. Fails unless old_string matches exactly once.
#[derive(Deserialize, ToolSchema)]
#[tool(approval)]
pub struct EditFile {
    /// Full path of the file to edit.
    path: String,
    /// Exact text to replace, with enough context to be unique.
    old_string: String,
    /// Text to put in its place.
    new_string: String,
}

/// Delete a file. Fails if the path is a directory or does not exist.
#[derive(Deserialize, ToolSchema)]
#[tool(approval)]
pub struct DeleteFile {
    /// Full path of the file to delete.
    path: String,
}

impl Tool for DeleteFile {
    type Ctx = ();

    async fn run(self, _ctx: &()) -> Result<ToolResult, String> {
        tokio::fs::remove_file(&self.path)
            .await
            .map(|()| ToolResult::text(format!("deleted '{}'", self.path)))
            .map_err(|e| format!("could not delete '{}': {e}", self.path))
    }
}

impl Tool for EditFile {
    type Ctx = ();

    async fn run(self, _ctx: &()) -> Result<ToolResult, String> {
        if self.old_string.is_empty() {
            return Err(format!(
                "could not edit '{}': old_string is empty",
                self.path
            ));
        }
        let text = tokio::fs::read_to_string(&self.path)
            .await
            .map_err(|e| format!("could not edit '{}': {e}", self.path))?;
        match text.matches(&self.old_string).count() {
            0 => Err(format!(
                "could not edit '{}': old_string not found",
                self.path
            )),
            1 => tokio::fs::write(
                &self.path,
                text.replacen(&self.old_string, &self.new_string, 1),
            )
            .await
            .map(|()| ToolResult::text(format!("edited '{}'", self.path)))
            .map_err(|e| format!("could not edit '{}': {e}", self.path)),
            n => Err(format!(
                "could not edit '{}': old_string matches {n} times; include more surrounding text so it matches once",
                self.path
            )),
        }
    }
}
