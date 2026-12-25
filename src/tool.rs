use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use futures::FutureExt;
use futures::future::{self, BoxFuture};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::skills::SkillRegistry;

const MAX_FILE_BYTES: usize = 1024 * 1024;

pub type ToolRun = BoxFuture<'static, String>;

pub struct ToolSpec {
    pub name: &'static str,
    pub description: Option<&'static str>,
    pub parameters: Value,
    start: fn(&str, &mut SkillRegistry) -> serde_json::Result<ToolRun>,
}

#[derive(Deserialize)]
struct LoadSkillArgs {
    name: String,
}

#[derive(Deserialize)]
struct OpenFileArgs {
    path: String,
}

#[derive(Deserialize)]
struct WriteFileArgs {
    path: String,
    content: String,
}

#[derive(Deserialize)]
struct EditFileArgs {
    path: String,
    old_string: String,
    new_string: String,
}

fn blocking(work: impl FnOnce() -> String + Send + 'static) -> ToolRun {
    async move {
        tokio::task::spawn_blocking(work)
            .await
            .unwrap_or_else(|e| format!("error: {e}"))
    }
    .boxed()
}

fn invalid_input(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn load_skill(arguments: &str, skills: &mut SkillRegistry) -> serde_json::Result<ToolRun> {
    let args: LoadSkillArgs = serde_json::from_str(arguments)?;
    let output = skills
        .activate(&args.name)
        .unwrap_or_else(|e| format!("error: {e}"));
    Ok(future::ready(output).boxed())
}

fn open_file(arguments: &str, _: &mut SkillRegistry) -> serde_json::Result<ToolRun> {
    let args: OpenFileArgs = serde_json::from_str(arguments)?;
    Ok(blocking(move || {
        read_capped(&args.path)
            .unwrap_or_else(|e| format!("error: could not read '{}': {e}", args.path))
    }))
}

fn write_file(arguments: &str, _: &mut SkillRegistry) -> serde_json::Result<ToolRun> {
    let args: WriteFileArgs = serde_json::from_str(arguments)?;
    Ok(blocking(move || {
        write_creating_parents(&args.path, &args.content)
            .map(|()| format!("wrote {} bytes to '{}'", args.content.len(), args.path))
            .unwrap_or_else(|e| format!("error: could not write '{}': {e}", args.path))
    }))
}

fn edit_file(arguments: &str, _: &mut SkillRegistry) -> serde_json::Result<ToolRun> {
    let args: EditFileArgs = serde_json::from_str(arguments)?;
    Ok(blocking(move || {
        replace_unique(&args.path, &args.old_string, &args.new_string)
            .map(|()| format!("edited '{}'", args.path))
            .unwrap_or_else(|e| format!("error: could not edit '{}': {e}", args.path))
    }))
}

fn write_creating_parents(path: &str, content: &str) -> io::Result<()> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)
}

fn replace_unique(path: &str, old: &str, new: &str) -> io::Result<()> {
    if old.is_empty() {
        return Err(invalid_input("old_string is empty"));
    }
    let text = fs::read_to_string(path)?;
    match text.matches(old).count() {
        0 => Err(invalid_input("old_string not found")),
        1 => fs::write(path, text.replacen(old, new, 1)),
        n => Err(invalid_input(format!(
            "old_string matches {n} times; include more surrounding text so it matches once"
        ))),
    }
}

fn read_capped(path: &str) -> io::Result<String> {
    if !fs::metadata(path)?.is_file() {
        return Err(invalid_input("not a file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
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

fn string_parameters(fields: &[(&str, &str)]) -> Value {
    let properties: serde_json::Map<String, Value> = fields
        .iter()
        .map(|(name, description)| {
            let schema = json!({ "type": "string", "description": description });
            (name.to_string(), schema)
        })
        .collect();
    let required: Vec<&str> = fields.iter().map(|(name, _)| *name).collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

pub struct ToolRegistry {
    specs: Vec<ToolSpec>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        let load_skill = ToolSpec {
            name: "load_skill",
            description: None,
            parameters: string_parameters(&[("name", "Name of the skill to load.")]),
            start: load_skill,
        };
        let open_file = ToolSpec {
            name: "open_file",
            description: Some("Open a file when given a full path and return its contents."),
            parameters: string_parameters(&[("path", "Full path of the file to open.")]),
            start: open_file,
        };
        let write_file = ToolSpec {
            name: "write_file",
            description: Some(
                "Create a file, or replace the whole contents of an existing one. Missing parent directories are created.",
            ),
            parameters: string_parameters(&[
                ("path", "Full path of the file to write."),
                ("content", "Complete new contents of the file."),
            ]),
            start: write_file,
        };
        let edit_file = ToolSpec {
            name: "edit_file",
            description: Some(
                "Replace one exact occurrence of old_string with new_string in an existing file. Fails unless old_string matches exactly once.",
            ),
            parameters: string_parameters(&[
                ("path", "Full path of the file to edit."),
                (
                    "old_string",
                    "Exact text to replace, with enough context to be unique.",
                ),
                ("new_string", "Text to put in its place."),
            ]),
            start: edit_file,
        };
        Self {
            specs: vec![load_skill, open_file, write_file, edit_file],
        }
    }

    pub fn specs(&self) -> &[ToolSpec] {
        &self.specs
    }

    pub fn start(&self, name: &str, arguments: &str, skills: &mut SkillRegistry) -> ToolRun {
        let started = match self.specs.iter().find(|spec| spec.name == name) {
            Some(spec) => (spec.start)(arguments, skills)
                .map_err(|e| format!("error: invalid arguments: {e}")),
            None => Err(format!("error: unknown tool '{name}'")),
        };
        started.unwrap_or_else(|error| future::ready(error).boxed())
    }
}
