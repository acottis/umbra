use std::fs::{self, File};
use std::future::Future;
use std::io::{self, Read};
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const MAX_FILE_BYTES: usize = 1024 * 1024;

pub type ToolFuture = Pin<Box<dyn Future<Output = String> + Send + 'static>>;

pub trait Tool: Send + Sync + 'static {
    type Input: DeserializeOwned + Send;
    type Output: Serialize + Send;

    const NAME: &'static str;
    const DESCRIPTION: Option<&'static str>;

    fn parameters() -> Value;

    fn call(&self, input: Self::Input)
    -> impl Future<Output = Result<Self::Output, String>> + Send;
}

pub struct ToolSpec {
    pub name: &'static str,
    pub description: Option<&'static str>,
    pub parameters: Value,
    run: Box<dyn Fn(&str) -> ToolFuture + Send + Sync>,
}

fn from_tool<T: Tool>(tool: T) -> ToolSpec {
    let tool = Arc::new(tool);
    ToolSpec {
        name: T::NAME,
        description: T::DESCRIPTION,
        parameters: T::parameters(),
        run: Box::new(move |arguments: &str| {
            let input: T::Input = match serde_json::from_str(arguments) {
                Ok(input) => input,
                Err(e) => {
                    return Box::pin(std::future::ready(format!("error: invalid arguments: {e}")));
                }
            };
            let tool = Arc::clone(&tool);
            Box::pin(async move {
                match tool.call(input).await {
                    Ok(output) => output_to_string(output),
                    Err(e) => format!("error: {e}"),
                }
            })
        }),
    }
}

fn output_to_string(output: impl Serialize) -> String {
    match serde_json::to_value(output) {
        Ok(Value::String(text)) => text,
        Ok(value) => serde_json::to_string(&value).unwrap_or_else(|e| format!("error: {e}")),
        Err(e) => format!("error: {e}"),
    }
}

fn blocking(
    work: impl FnOnce() -> Result<String, String> + Send + 'static,
) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'static>> {
    Box::pin(async move {
        match tokio::task::spawn_blocking(work).await {
            Ok(result) => result,
            Err(e) => Err(format!("error: {e}")),
        }
    })
}

fn invalid_input(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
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

#[derive(Deserialize)]
struct OpenFileInput {
    path: String,
}

struct OpenFile;

impl Tool for OpenFile {
    type Input = OpenFileInput;
    type Output = String;

    const NAME: &'static str = "open_file";
    const DESCRIPTION: Option<&'static str> =
        Some("Open a file when given a full path and return its contents.");

    fn parameters() -> Value {
        string_parameters(&[("path", "Full path of the file to open.")])
    }

    async fn call(&self, input: Self::Input) -> Result<Self::Output, String> {
        blocking(move || {
            read_capped(&input.path).map_err(|e| format!("could not read '{}': {e}", input.path))
        })
        .await
    }
}

#[derive(Deserialize)]
struct WriteFileInput {
    path: String,
    content: String,
}

#[allow(dead_code)]
struct WriteFile;

#[allow(dead_code)]
impl Tool for WriteFile {
    type Input = WriteFileInput;
    type Output = String;

    const NAME: &'static str = "write_file";
    const DESCRIPTION: Option<&'static str> = Some(
        "Create a file, or replace the whole contents of an existing one. Missing parent directories are created.",
    );

    fn parameters() -> Value {
        string_parameters(&[
            ("path", "Full path of the file to write."),
            ("content", "Complete new contents of the file."),
        ])
    }

    async fn call(&self, input: Self::Input) -> Result<Self::Output, String> {
        blocking(move || {
            write_creating_parents(&input.path, &input.content)
                .map(|()| format!("wrote {} bytes to '{}'", input.content.len(), input.path))
                .map_err(|e| format!("could not write '{}': {e}", input.path))
        })
        .await
    }
}

#[derive(Deserialize)]
struct EditFileInput {
    path: String,
    old_string: String,
    new_string: String,
}

struct EditFile;

impl Tool for EditFile {
    type Input = EditFileInput;
    type Output = String;

    const NAME: &'static str = "edit_file";
    const DESCRIPTION: Option<&'static str> = Some(
        "Replace one exact occurrence of old_string with new_string in an existing file. Fails unless old_string matches exactly once.",
    );

    fn parameters() -> Value {
        string_parameters(&[
            ("path", "Full path of the file to edit."),
            (
                "old_string",
                "Exact text to replace, with enough context to be unique.",
            ),
            ("new_string", "Text to put in its place."),
        ])
    }

    async fn call(&self, input: Self::Input) -> Result<Self::Output, String> {
        blocking(move || {
            replace_unique(&input.path, &input.old_string, &input.new_string)
                .map(|()| format!("edited '{}'", input.path))
                .map_err(|e| format!("could not edit '{}': {e}", input.path))
        })
        .await
    }
}

pub struct ToolRegistry {
    tools: Vec<ToolSpec>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: vec![from_tool(OpenFile), from_tool(EditFile)],
        }
    }

    pub fn specs(&self) -> &[ToolSpec] {
        &self.tools
    }

    pub fn start(&self, name: &str, arguments: &str) -> ToolFuture {
        match self.tools.iter().find(|tool| tool.name == name) {
            Some(tool) => (tool.run)(arguments),
            None => Box::pin(std::future::ready(format!("error: unknown tool '{name}'"))),
        }
    }
}
