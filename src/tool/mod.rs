mod file;

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

pub type ToolFuture = Pin<Box<dyn Future<Output = Result<String, ToolError>> + Send + 'static>>;

pub enum ToolError {
    InvalidArguments(serde_json::Error),
    UnknownTool(String),
    Declined(String),
    Failed(String),
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArguments(e) => write!(f, "invalid arguments: {e}"),
            Self::UnknownTool(name) => write!(f, "unknown tool '{name}'"),
            Self::Declined(name) => write!(f, "user declined the tool call '{name}'"),
            Self::Failed(e) => write!(f, "{e}"),
        }
    }
}

pub trait Tool: Send + Sync + 'static {
    type Input: DeserializeOwned + Send;
    type Output: Serialize + Send;

    const NAME: &'static str;
    const DESCRIPTION: Option<&'static str>;
    const REQUIRES_APPROVAL: bool;

    fn parameters() -> Value;

    fn call(input: Self::Input) -> impl Future<Output = Result<Self::Output, String>> + Send;
}

pub struct ToolSpec {
    pub name: &'static str,
    pub description: Option<&'static str>,
    pub requires_approval: bool,
    pub parameters: Value,
    run: Box<dyn Fn(&str) -> ToolFuture + Send + Sync>,
}

fn from_tool<T: Tool>() -> ToolSpec {
    ToolSpec {
        name: T::NAME,
        description: T::DESCRIPTION,
        requires_approval: T::REQUIRES_APPROVAL,
        parameters: T::parameters(),
        run: Box::new(move |arguments: &str| {
            let input: T::Input = match serde_json::from_str(arguments) {
                Ok(input) => input,
                Err(e) => {
                    return Box::pin(std::future::ready(Err(ToolError::InvalidArguments(e))));
                }
            };
            Box::pin(async move {
                let output = match T::call(input).await {
                    Ok(output) => output,
                    Err(e) => return Err(ToolError::Failed(e)),
                };
                if let Ok(Value::String(text)) = serde_json::to_value(&output) {
                    return Ok(text);
                }
                serde_json::to_string(&output).map_err(|e| ToolError::Failed(e.to_string()))
            })
        }),
    }
}

pub struct ToolRegistry {
    tools: Vec<ToolSpec>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: vec![
                from_tool::<file::OpenFile>(),
                from_tool::<file::EditFile>(),
                from_tool::<file::WriteFile>(),
            ],
        }
    }

    pub fn specs(&self) -> &[ToolSpec] {
        &self.tools
    }

    pub fn requires_approval(&self, name: &str) -> bool {
        self.tools
            .iter()
            .find(|tool| tool.name == name)
            .is_some_and(|tool| tool.requires_approval)
    }

    pub fn start(&self, name: &str, arguments: &str) -> ToolFuture {
        match self.tools.iter().find(|tool| tool.name == name) {
            Some(tool) => (tool.run)(arguments),
            None => Box::pin(std::future::ready(Err(ToolError::UnknownTool(
                name.to_string(),
            )))),
        }
    }
}
