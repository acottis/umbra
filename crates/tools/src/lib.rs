use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;

pub use tools_macros::Tool;

pub type ToolFuture = Pin<Box<dyn Future<Output = Result<ToolResult, ToolError>> + Send + 'static>>;

/// What a tool returns: text, plus any images to show the model alongside it,
/// as base64 data URLs.
pub struct ToolResult {
    pub text: String,
    pub images: Vec<String>,
}

impl ToolResult {
    pub fn text(text: String) -> Self {
        Self {
            text,
            images: Vec::new(),
        }
    }
}

/// Implemented by the `Tool` derive. The derive generates `spec()` from the
/// struct's fields and doc comments; the only part a tool author writes is
/// `async fn run(self, ctx: &Self::Ctx) -> Result<ToolResult, String>`.
/// `Ctx` is the dependency type declared with `#[tool(ctx = D)]` (default
/// `()`); `spec()` captures an `Arc<Ctx>` in the generated `run` closure,
/// supplied at registration time.
pub trait Tool {
    type Ctx: Send + Sync + 'static;
    fn spec(ctx: Arc<Self::Ctx>) -> ToolSpec;
}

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

pub struct ToolSpec {
    pub name: &'static str,
    pub description: Option<&'static str>,
    pub requires_approval: bool,
    pub parameters: Value,
    pub run: Box<dyn Fn(&str) -> ToolFuture + Send + Sync>,
}

pub struct ToolRegistry {
    tools: Vec<ToolSpec>,
}

pub struct ToolRegistryBuilder {
    tools: Vec<ToolSpec>,
}

impl ToolRegistryBuilder {
    pub fn add<T: Tool<Ctx = ()>>(mut self) -> Self {
        self.tools.push(T::spec(Arc::new(())));
        self
    }

    pub fn add_with_ctx<T: Tool>(mut self, ctx: Arc<T::Ctx>) -> Self {
        self.tools.push(T::spec(ctx));
        self
    }

    pub fn build(self) -> ToolRegistry {
        ToolRegistry { tools: self.tools }
    }
}

impl ToolRegistry {
    pub fn builder() -> ToolRegistryBuilder {
        ToolRegistryBuilder { tools: Vec::new() }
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
