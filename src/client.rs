use std::time::Duration;

use crate::builtins::Spec;
use crate::chat::{ChatMessage, Message, Outcome, ToolCall, ToolOutput};
use crate::paths::home_dir;
use serde::Deserialize;
use serde_json::{Value, json};
use tools::Part;

#[derive(Clone, Copy, PartialEq)]
pub enum Effort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

const EFFORT_LEVELS: [(&str, Effort); 7] = [
    ("none", Effort::None),
    ("minimal", Effort::Minimal),
    ("low", Effort::Low),
    ("medium", Effort::Medium),
    ("high", Effort::High),
    ("xhigh", Effort::Xhigh),
    ("max", Effort::Max),
];

fn parse_effort(name: &str) -> Option<Effort> {
    EFFORT_LEVELS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, e)| *e)
}

fn label_of(effort: &Effort) -> &'static str {
    EFFORT_LEVELS
        .iter()
        .find(|(_, e)| e == effort)
        .map_or("", |(n, _)| *n)
}

pub enum EffortError {
    Unknown,
    Unsupported(&'static str),
}

#[derive(Default)]
pub struct ModelInfo {
    pub model: String,
    pub available: Option<Vec<String>>,
    pub efforts: Option<Vec<Effort>>,
    pub context_window: Option<u32>,
}

pub struct LlmClient {
    http: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    default_model: String,
    available: Option<Vec<String>>,
    system_prompt: Option<String>,
}

impl LlmClient {
    pub fn from_env() -> Self {
        let base_url = std::env::var("ANTHROPIC_BASE_URL")
            .unwrap_or_else(|_| "http://localhost:8080".to_string());
        let base_url = format!(
            "{}/v1",
            base_url.trim_end_matches('/').trim_end_matches("/v1")
        );
        let api_key = std::env::var("ANTHROPIC_AUTH_TOKEN").ok();
        let system_prompt = [std::env::current_dir().ok(), home_dir()]
            .into_iter()
            .flatten()
            .find_map(|base| std::fs::read_to_string(base.join(".umbra").join("system.md")).ok())
            .map(|prompt| prompt.trim().to_string())
            .filter(|prompt| !prompt.is_empty());
        Self {
            http: reqwest::Client::new(),
            base_url,
            api_key,
            default_model: std::env::var("ANTHROPIC_MODEL")
                .unwrap_or_else(|_| "qwen4-nvfp4".to_string()),
            available: None,
            system_prompt,
        }
    }

    pub fn default_model(&self) -> Model {
        Model::new(self.default_model.clone())
    }

    pub fn model_names(&self) -> &[String] {
        self.available.as_deref().unwrap_or(&[])
    }

    pub fn set_available(&mut self, models: Vec<String>) {
        self.available = Some(models);
    }

    pub fn has_model(&self, name: &str) -> bool {
        self.available
            .as_ref()
            .is_none_or(|available| available.iter().any(|model| model == name))
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let request = self
            .http
            .request(method, format!("{}{path}", self.base_url));
        match &self.api_key {
            Some(api_key) => request.bearer_auth(api_key),
            None => request,
        }
    }

    pub fn fetch_model_info(
        &self,
        model: &Model,
    ) -> impl Future<Output = ModelInfo> + Send + use<> {
        let request = self
            .request(reqwest::Method::GET, "/models")
            .timeout(Duration::from_secs(5));
        fetch_model_info(request, model.name.clone())
    }

    pub fn stream<F>(
        &self,
        model: &Model,
        messages: &[Message],
        tools: &[Spec],
        instruction: &str,
        emit: F,
    ) -> impl Future<Output = Result<(), String>> + Send + use<F>
    where
        F: Fn(StreamEvent) + Send + 'static,
    {
        let mut body = json!({
            "model": model.name,
            "input": messages.iter().filter_map(input_item).collect::<Vec<_>>(),
            "tools": tools.iter().map(provider_tool).collect::<Vec<_>>(),
            "reasoning": { "effort": model.effort_label() },
            "stream": true,
        });
        body["instructions"] = match &self.system_prompt {
            Some(prompt) => json!(format!("{prompt}\n\n{instruction}")),
            None => json!(instruction),
        };
        run_stream(
            self.request(reqwest::Method::POST, "/responses")
                .json(&body),
            emit,
        )
    }
}

#[derive(Clone)]
pub struct Model {
    name: String,
    effort: Effort,
    supported: Option<Vec<Effort>>,
    context_window: Option<u32>,
}

impl Model {
    pub fn new(name: String) -> Self {
        Self {
            name,
            effort: Effort::Max,
            supported: None,
            context_window: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn effort_label(&self) -> &'static str {
        label_of(&self.effort)
    }

    pub fn effort_names(&self) -> Vec<&'static str> {
        EFFORT_LEVELS
            .iter()
            .filter(|(_, effort)| self.supports(effort))
            .map(|(name, _)| *name)
            .collect()
    }

    pub fn set_effort(&mut self, name: &str) -> Result<&'static str, EffortError> {
        let effort = parse_effort(name).ok_or(EffortError::Unknown)?;
        let label = label_of(&effort);
        if !self.supports(&effort) {
            return Err(EffortError::Unsupported(label));
        }
        self.effort = effort;
        Ok(label)
    }

    fn supports(&self, effort: &Effort) -> bool {
        self.supported
            .as_ref()
            .is_none_or(|supported| supported.contains(effort))
    }

    pub fn context_window(&self) -> Option<u32> {
        self.context_window
    }

    pub fn apply_info(&mut self, info: ModelInfo) {
        if info.model != self.name {
            return;
        }
        if let Some(efforts) = info.efforts {
            self.supported = Some(efforts);
        }
        if let Some(window) = info.context_window {
            self.context_window = Some(window);
        }
    }
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
    context_length: Option<u32>,
    meta: Option<ModelMeta>,
    reasoning: Option<Reasoning>,
}

#[derive(Deserialize)]
struct ModelMeta {
    n_ctx: Option<u32>,
}

#[derive(Deserialize)]
struct Reasoning {
    #[serde(default)]
    supported_efforts: Vec<String>,
}

async fn fetch_model_info(request: reqwest::RequestBuilder, model: String) -> ModelInfo {
    let mut info = ModelInfo {
        model,
        ..Default::default()
    };
    let Ok(response) = request.send().await.and_then(|r| r.error_for_status()) else {
        return info;
    };
    let Ok(list) = response.json::<ModelList>().await else {
        return info;
    };
    if let Some(entry) = list.data.iter().find(|m| m.id == info.model) {
        info.context_window = entry
            .context_length
            .or(entry.meta.as_ref().and_then(|meta| meta.n_ctx));
        info.efforts = entry
            .reasoning
            .as_ref()
            .map(|reasoning| {
                reasoning
                    .supported_efforts
                    .iter()
                    .filter_map(|name| parse_effort(name))
                    .collect::<Vec<_>>()
            })
            .filter(|efforts| !efforts.is_empty());
    }
    let available: Vec<String> = list.data.into_iter().map(|m| m.id).collect();
    info.available = (!available.is_empty()).then_some(available);
    info
}

async fn run_stream<F>(request: reqwest::RequestBuilder, emit: F) -> Result<(), String>
where
    F: Fn(StreamEvent) + Send + 'static,
{
    let mut response = request.send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(format!("{status}: {body}"));
    }
    let mut buffer = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        buffer.extend_from_slice(&chunk);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let Some(data) = line.strip_prefix(b"data:") else {
                continue;
            };
            if let Ok(value) = serde_json::from_slice::<Value>(data) {
                let event = Event::deserialize(value).map_err(|e| {
                    format!(
                        "bad stream event: {e}: {}",
                        String::from_utf8_lossy(data).trim()
                    )
                })?;
                on_event(event, &emit)?;
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Event {
    #[serde(rename = "response.output_text.delta")]
    TextDelta { delta: String },
    #[serde(
        rename = "response.reasoning_text.delta",
        alias = "response.reasoning_summary_text.delta"
    )]
    ReasoningDelta { item_id: String, delta: String },
    #[serde(rename = "response.output_item.done")]
    ItemDone { item: Item },
    #[serde(rename = "response.completed")]
    Completed { response: Completed },
    #[serde(rename = "response.failed")]
    Failed { response: Failed },
    #[serde(rename = "error")]
    Error { message: String },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Item {
    FunctionCall(ToolCall),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Completed {
    usage: Option<Usage>,
}

#[derive(Clone, Copy, Default, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u32,
    #[serde(default)]
    pub output_tokens: u32,
    #[serde(default)]
    pub total_tokens: u32,
    #[serde(default)]
    pub input_tokens_details: InputDetails,
    #[serde(default)]
    pub output_tokens_details: OutputDetails,
}

#[derive(Clone, Copy, Default, Deserialize)]
pub struct InputDetails {
    #[serde(default)]
    pub cached_tokens: u32,
}

#[derive(Clone, Copy, Default, Deserialize)]
pub struct OutputDetails {
    #[serde(default)]
    pub reasoning_tokens: u32,
}

impl Usage {
    pub fn total(self) -> u32 {
        self.total_tokens.max(self.input_tokens + self.output_tokens)
    }

    pub fn reasoning_tokens(self) -> u32 {
        self.output_tokens_details.reasoning_tokens
    }

    pub fn cached_tokens(self) -> u32 {
        self.input_tokens_details.cached_tokens
    }

    pub fn add(&mut self, other: Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.total_tokens += other.total_tokens;
        self.input_tokens_details.cached_tokens += other.cached_tokens();
        self.output_tokens_details.reasoning_tokens += other.reasoning_tokens();
    }
}

#[derive(Deserialize)]
struct Failed {
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
}

fn on_event(event: Event, emit: &impl Fn(StreamEvent)) -> Result<(), String> {
    match event {
        Event::TextDelta { delta } => emit(StreamEvent::Delta(delta)),
        Event::ReasoningDelta { item_id, delta } => emit(StreamEvent::ReasoningDelta {
            item_id,
            text: delta,
        }),
        Event::ItemDone {
            item: Item::FunctionCall(call),
        } => emit(StreamEvent::ToolCall(call)),
        Event::Completed { response } => {
            if let Some(usage) = response.usage {
                emit(StreamEvent::Usage(usage));
            }
        }
        Event::Failed { response } => {
            return Err(match response.error {
                Some(error) => format!("model error: {}", error.message),
                None => "model error".to_string(),
            });
        }
        Event::Error { message } => return Err(format!("model error: {message}")),
        Event::ItemDone { item: Item::Other } | Event::Other => {}
    }
    Ok(())
}

pub enum StreamEvent {
    Delta(String),
    ReasoningDelta { item_id: String, text: String },
    ToolCall(ToolCall),
    Usage(Usage),
}

fn provider_tool(spec: &Spec) -> Value {
    json!({
        "type": "function",
        "name": spec.name,
        "description": spec.description,
        "parameters": spec.parameters,
        "strict": false,
    })
}

fn text_part(text: &str) -> Value {
    json!({ "type": "input_text", "text": text })
}

fn image_part(data_url: &str) -> Value {
    json!({ "type": "input_image", "detail": "auto", "image_url": data_url })
}

fn content(m: &ChatMessage) -> Value {
    if m.images.is_empty() {
        return json!(m.text);
    }
    let mut parts: Vec<_> = m.images.iter().map(|i| image_part(&i.data_url)).collect();
    if !m.text.is_empty() {
        parts.push(text_part(&m.text));
    }
    json!(parts)
}

fn tool_output(out: &ToolOutput) -> Value {
    match &out.outcome {
        Outcome::Done(output)
            if output
                .parts
                .iter()
                .any(|part| matches!(part, Part::Image(_))) =>
        {
            let mut parts: Vec<_> = output
                .parts
                .iter()
                .map(|part| match part {
                    Part::Text(text) => text_part(text),
                    Part::Image(url) => image_part(url),
                })
                .collect();
            if let Some(comment) = &out.comment {
                parts.push(text_part(&format!("user comment: {comment}")));
            }
            json!(parts)
        }
        _ => json!(out.text()),
    }
}

fn input_item(m: &Message) -> Option<Value> {
    Some(match m {
        Message::Notice(_) | Message::Error(_) => return None,
        Message::Chat(m) if m.text.is_empty() && m.images.is_empty() => return None,
        Message::Chat(m) => json!({
            "type": "message",
            "role": m.role,
            "content": content(m),
        }),
        Message::Thinking(t) => json!({
            "type": "reasoning",
            "id": t.item_id,
            "summary": [{ "type": "summary_text", "text": t.text }],
        }),
        Message::ToolCall(call) => {
            let mut item = json!(call);
            item["type"] = json!("function_call");
            item["reason"].take();
            item
        }
        Message::ToolOutput(out) => json!({
            "type": "function_call_output",
            "call_id": out.call_id,
            "name": out.name,
            "output": tool_output(out),
        }),
    })
}
