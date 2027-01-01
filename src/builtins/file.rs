use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use similar::TextDiff;
use tokio::io::{AsyncBufReadExt, BufReader};
use tools::{Confirm, Prepared, Schema, Tool};

use super::Detail;

const MAX_LINE_CHARS: usize = 2000;
const MAX_LINES: usize = 2000;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_GLOB_RESULTS: usize = 1000;

fn as_text<'a>(bytes: &'a [u8], path: &str, action: &str) -> Result<&'a str, String> {
    std::str::from_utf8(bytes).map_err(|e| format!("could not {action} '{path}': {e}"))
}

fn diff(path: &str, before: &str, after: &str) -> Detail {
    let diff = TextDiff::from_lines(before, after)
        .unified_diff()
        .header(path, path)
        .to_string();
    if diff.is_empty() {
        Detail::None
    } else {
        Detail::Diff(diff)
    }
}

async fn read_bytes(path: &str) -> Result<Option<Vec<u8>>, String> {
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("could not read '{path}': {e}")),
    }
}

async fn ensure_unchanged(path: &str, before: Option<&[u8]>, verb: &str) -> Result<(), String> {
    if read_bytes(path).await?.as_deref() != before {
        return Err(format!(
            "could not {verb} '{path}': file changed after preview; request approval again"
        ));
    }
    Ok(())
}

async fn write_text(path: &str, text: &str) -> Result<(), String> {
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

/// Read a file when given a full path and return a window of its lines. Lines longer than 2000 characters are truncated.
#[derive(Deserialize, Schema)]
#[tool(reason)]
pub struct ReadFile {
    /// Full path of the file to open.
    path: String,
    /// 1-based number of the first line to return. Defaults to 1.
    offset: Option<usize>,
    /// Maximum number of lines to return. Defaults to 2000.
    limit: Option<usize>,
}

impl Tool for ReadFile {
    type Ctx = ();
    type Output = String;

    async fn run(self, _ctx: &()) -> Result<String, String> {
        let file = tokio::fs::File::open(&self.path)
            .await
            .map_err(|e| format!("could not read '{}': {e}", self.path))?;
        let mut lines = BufReader::new(file).lines();
        let offset = self.offset.unwrap_or(1);
        let limit = self.limit.unwrap_or(MAX_LINES);
        let mut line_number = 0;
        let mut out = Vec::new();
        let mut total_bytes = 0;
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|e| format!("could not read '{}': {e}", self.path))?
        {
            if line.contains('\0') {
                return Err(format!("could not read '{}': not a text file", self.path));
            }
            line_number += 1;
            if line_number < offset {
                continue;
            }
            if out.len() >= limit {
                break;
            }
            let mut capped: String = line.chars().take(MAX_LINE_CHARS).collect();
            if capped.len() != line.len() {
                capped.push('…');
            }
            if total_bytes + capped.len() > MAX_BYTES {
                break;
            }
            total_bytes += capped.len();
            out.push(capped);
        }
        Ok(out.join("\n"))
    }
}

/// Find paths matching any of the given glob patterns.
#[derive(Deserialize, Schema)]
#[tool(reason)]
pub struct Glob {
    /// Glob patterns, e.g. `**/*.rs` or `src/**/*.md`.
    patterns: Vec<String>,
    /// Directory to search from. Defaults to the current working directory.
    path: Option<String>,
    /// Include directories in the results.
    include_dirs: Option<bool>,
    /// Include files and directories excluded by `.gitignore` and related git ignore files.
    include_gitignored: Option<bool>,
}

impl Tool for Glob {
    type Ctx = ();
    type Output = String;

    async fn run(self, _ctx: &()) -> Result<String, String> {
        let root = match &self.path {
            Some(path) => Path::new(path).to_path_buf(),
            None => std::env::current_dir().map_err(|e| e.to_string())?,
        };
        if !root.is_dir() {
            return Err(format!(
                "could not search '{}': not a directory",
                root.display()
            ));
        }
        let mut set = globset::GlobSetBuilder::new();
        for pattern in &self.patterns {
            let glob = globset::GlobBuilder::new(pattern)
                .literal_separator(true)
                .build()
                .map_err(|e| format!("invalid pattern '{pattern}': {e}"))?;
            set.add(glob);
        }
        let set = set.build().map_err(|e| e.to_string())?;
        let include_dirs = self.include_dirs.unwrap_or(false);
        let include_gitignored = self.include_gitignored.unwrap_or(false);
        let mut builder = ignore::WalkBuilder::new(&root);
        builder
            .git_ignore(!include_gitignored)
            .git_global(!include_gitignored)
            .git_exclude(!include_gitignored);
        let mut matches = Vec::new();
        for entry in builder.build() {
            let Ok(entry) = entry else { continue };
            if !include_dirs && entry.file_type().is_some_and(|ty| ty.is_dir()) {
                continue;
            }
            let Ok(relative) = entry.path().strip_prefix(&root) else {
                continue;
            };
            if set.is_match(relative) {
                matches.push(relative.display().to_string());
            }
        }
        matches.sort();
        if matches.len() > MAX_GLOB_RESULTS {
            matches.truncate(MAX_GLOB_RESULTS);
            matches.push("[truncated]".to_string());
        }
        Ok(matches.join("\n"))
    }
}

/// Create a file, or replace the whole contents of an existing one. Missing parent directories are created.
#[derive(Deserialize, Schema)]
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
        let before = read_bytes(&self.path).await?;
        let before_text = match &before {
            Some(bytes) => as_text(bytes, &self.path, "preview")?,
            None => "",
        };
        Ok((diff(&self.path, before_text, &self.content), before))
    }

    async fn run(self, before: Self::Prepared, _ctx: &()) -> Result<String, String> {
        ensure_unchanged(&self.path, before.as_deref(), "write").await?;
        write_text(&self.path, &self.content).await?;
        Ok(format!(
            "wrote {} bytes to '{}'",
            self.content.len(),
            self.path
        ))
    }
}

/// Replace one exact occurrence of old_string with new_string in an existing file. Fails unless old_string matches exactly once.
#[derive(Deserialize, Schema)]
#[tool(reason)]
pub struct EditFile {
    /// Full path of the file to edit.
    path: String,
    /// Exact text to replace, with enough context to be unique.
    old_string: String,
    /// Text to put in its place.
    new_string: String,
}

impl Prepared for EditFile {
    type Ctx = ();
    type Output = String;
    type Detail = Detail;
    type Prepared = (Vec<u8>, String);

    async fn prepare(&self, _ctx: &()) -> Result<(Detail, Self::Prepared), String> {
        let before = read_bytes(&self.path)
            .await?
            .ok_or_else(|| format!("could not edit '{}': file does not exist", self.path))?;
        let before_text = as_text(&before, &self.path, "edit")?;
        let after = self.apply(before_text)?;
        Ok((diff(&self.path, before_text, &after), (before, after)))
    }

    async fn run(self, prepared: Self::Prepared, _ctx: &()) -> Result<String, String> {
        let (before, after) = prepared;
        ensure_unchanged(&self.path, Some(&before), "edit").await?;
        write_text(&self.path, &after).await?;
        Ok(format!("edited '{}'", self.path))
    }
}

impl EditFile {
    fn apply(&self, before: &str) -> Result<String, String> {
        if self.old_string.is_empty() {
            return Err(format!(
                "could not edit '{}': old_string is empty",
                self.path
            ));
        }
        match before.matches(&self.old_string).count() {
            0 => Err(format!(
                "could not edit '{}': old_string not found",
                self.path
            )),
            1 => Ok(before.replacen(&self.old_string, &self.new_string, 1)),
            n => Err(format!(
                "could not edit '{}': old_string matches {n} times; include more surrounding text so it matches once",
                self.path
            )),
        }
    }
}

/// Delete a file. Fails if the path is a directory or does not exist.
#[derive(Deserialize, Schema)]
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
