use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use similar::TextDiff;
use tokio::io::{AsyncBufReadExt, BufReader};
use tools::{Confirm, Prepared, Tool, ToolSchema};

use super::Detail;

fn diff(path: &str, old: &str, new: &str) -> Detail {
    let diff = TextDiff::from_lines(old, new)
        .unified_diff()
        .header(path, path)
        .to_string();
    if diff.is_empty() {
        Detail::None
    } else {
        Detail::Diff(diff)
    }
}

async fn snapshot(path: &str) -> Result<Option<Vec<u8>>, String> {
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("could not read '{path}': {e}")),
    }
}

async fn guard(path: &str, expected: Option<&[u8]>, verb: &str) -> Result<(), String> {
    if snapshot(path).await?.as_deref() != expected {
        return Err(format!(
            "could not {verb} '{path}': file changed after preview; request approval again"
        ));
    }
    Ok(())
}

async fn write(path: &str, text: &str) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("could not write '{path}': {e}"))?;
    }
    tokio::fs::write(path, text)
        .await
        .map_err(|e| format!("could not write '{path}': {e}"))
}

/// Open a file when given a full path and return a window of its lines. Lines longer than 2000 characters are truncated.
#[derive(Deserialize, ToolSchema)]
#[tool(reason)]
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
    type Output = String;

    async fn run(self, _ctx: &()) -> Result<String, String> {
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
        Ok(out.join("\n"))
    }
}

/// Create a file, or replace the whole contents of an existing one. Missing parent directories are created.
#[derive(Deserialize, ToolSchema)]
#[tool(reason)]
pub struct WriteFile {
    /// Full path of the file to write.
    path: String,
    /// Complete new contents of the file.
    content: String,
}

impl Prepared for WriteFile {
    type Ctx = ();
    type Output = String;
    type Detail = Detail;
    type Prepared = Option<Vec<u8>>;

    async fn prepare(&self, _ctx: &()) -> Result<(Detail, Self::Prepared), String> {
        let expected = snapshot(&self.path).await?;
        let old = match &expected {
            Some(bytes) => std::str::from_utf8(bytes)
                .map_err(|e| format!("could not preview '{}': {e}", self.path))?,
            None => "",
        };
        Ok((diff(&self.path, old, &self.content), expected))
    }

    async fn run(self, expected: Self::Prepared, _ctx: &()) -> Result<String, String> {
        guard(&self.path, expected.as_deref(), "write").await?;
        write(&self.path, &self.content).await?;
        Ok(format!(
            "wrote {} bytes to '{}'",
            self.content.len(),
            self.path
        ))
    }
}

/// Replace one exact occurrence of old_string with new_string in an existing file. Fails unless old_string matches exactly once.
#[derive(Deserialize, ToolSchema)]
#[tool(reason)]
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
#[tool(reason)]
pub struct DeleteFile {
    /// Full path of the file to delete.
    path: String,
}

impl Confirm for DeleteFile {
    type Ctx = ();
    type Output = String;
    type Detail = Detail;

    async fn run(self, _ctx: &()) -> Result<String, String> {
        tokio::fs::remove_file(&self.path)
            .await
            .map_err(|e| format!("could not delete '{}': {e}", self.path))?;
        Ok(format!("deleted '{}'", self.path))
    }
}

impl Prepared for EditFile {
    type Ctx = ();
    type Output = String;
    type Detail = Detail;
    type Prepared = Vec<u8>;

    async fn prepare(&self, _ctx: &()) -> Result<(Detail, Self::Prepared), String> {
        let expected = snapshot(&self.path)
            .await?
            .ok_or_else(|| format!("could not edit '{}': file does not exist", self.path))?;
        let old = std::str::from_utf8(&expected)
            .map_err(|e| format!("could not edit '{}': {e}", self.path))?;
        let new = self.edited(old)?;
        Ok((diff(&self.path, old, &new), expected))
    }

    async fn run(self, expected: Self::Prepared, _ctx: &()) -> Result<String, String> {
        guard(&self.path, Some(&expected), "edit").await?;
        let old = std::str::from_utf8(&expected)
            .map_err(|e| format!("could not edit '{}': {e}", self.path))?;
        let new = self.edited(old)?;
        write(&self.path, &new).await?;
        Ok(format!("edited '{}'", self.path))
    }
}

impl EditFile {
    fn edited(&self, old: &str) -> Result<String, String> {
        if self.old_string.is_empty() {
            return Err(format!(
                "could not edit '{}': old_string is empty",
                self.path
            ));
        }
        match old.matches(&self.old_string).count() {
            0 => Err(format!(
                "could not edit '{}': old_string not found",
                self.path
            )),
            1 => Ok(old.replacen(&self.old_string, &self.new_string, 1)),
            n => Err(format!(
                "could not edit '{}': old_string matches {n} times; include more surrounding text so it matches once",
                self.path
            )),
        }
    }
}
