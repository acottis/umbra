use std::time::Duration;

use crate::chat::{ChatMessage, Message, ToolCall};
use async_openai::{
    Client,
    config::OpenAIConfig,
    error::OpenAIError,
    types::responses::{
        CreateResponse, CreateResponseArgs, EasyInputContent, EasyInputMessage, FunctionCallOutput,
        FunctionCallOutputItemParam, FunctionTool, InputContent, InputImageContent, InputItem,
        InputParam, InputTextContent, Item, OutputItem, ReasoningItem, ResponseStreamEvent,
        SummaryPart, SummaryTextContent, Tool,
    },
};
use futures::StreamExt;
use serde_json::Value;
use tools::ToolSpec;

pub use async_openai::types::responses::ReasoningEffort as Effort;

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
    let name = name.to_ascii_lowercase();
    EFFORT_LEVELS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, e)| e.clone())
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
    client: Client<OpenAIConfig>,
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
    effort: Effort,
    supported: Option<Vec<Effort>>,
    context_window: Option<u32>,
    available: Option<Vec<String>>,
    system_prompt: Option<String>,
}

impl LlmClient {
    pub fn from_env() -> Self {
        let var = |name, default: &str| std::env::var(name).unwrap_or_else(|_| default.into());
        let base_url = var("ANTHROPIC_BASE_URL", "http://localhost:8080");
        let base_url = base_url.trim_end_matches('/');
        let base_url = format!("{}/v1", base_url.strip_suffix("/v1").unwrap_or(base_url));
        let api_key = var("ANTHROPIC_AUTH_TOKEN", "local");
        let http = reqwest::Client::new();
        let client = Client::build(
            http.clone(),
            OpenAIConfig::new()
                .with_api_key(api_key.clone())
                .with_api_base(base_url.clone()),
        );
        let system_prompt = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .and_then(|home| {
                std::fs::read_to_string(
                    std::path::Path::new(&home).join(".umbra").join("system.md"),
                )
                .ok()
            })
            .map(|prompt| prompt.trim().to_string())
            .filter(|prompt| !prompt.is_empty());
        Self {
            client,
            http,
            base_url,
            api_key,
            model: var("ANTHROPIC_MODEL", "qwen4-nvfp4"),
            effort: Effort::Max,
            supported: None,
            context_window: None,
            available: None,
            system_prompt,
        }
    }

    pub fn model(&self) -> &str {
        &self.model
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

    pub fn model_names(&self) -> &[String] {
        self.available.as_deref().unwrap_or(&[])
    }

    pub fn set_available(&mut self, models: Vec<String>) {
        self.available = Some(models);
    }

    pub fn set_model(&mut self, name: &str) -> bool {
        if let Some(available) = &self.available
            && !available.iter().any(|model| model == name)
        {
            return false;
        }
        self.model = name.to_string();
        self.effort = Effort::Max;
        self.supported = None;
        self.context_window = None;
        true
    }

    fn supports(&self, effort: &Effort) -> bool {
        self.supported
            .as_ref()
            .is_none_or(|supported| supported.contains(effort))
    }

    pub fn set_supported(&mut self, efforts: Vec<Effort>) {
        self.supported = Some(efforts);
    }

    pub fn context_window(&self) -> Option<u32> {
        self.context_window
    }

    pub fn set_context_window(&mut self, window: u32) {
        self.context_window = Some(window);
    }

    pub fn fetch_model_info(&self) -> impl Future<Output = ModelInfo> + Send + use<> {
        let request = self
            .http
            .get(format!("{}/models", self.base_url))
            .bearer_auth(&self.api_key)
            .timeout(Duration::from_secs(5));
        fetch_model_info(request, self.model.clone())
    }

    pub fn stream<F>(
        &self,
        messages: &[Message],
        tools: &[ToolSpec],
        emit: F,
    ) -> impl Future<Output = Result<(), String>> + Send + use<F>
    where
        F: Fn(StreamEvent) + Send + 'static,
    {
        let mut request = CreateResponseArgs::default();
        request
            .model(self.model.clone())
            .input(build_input(messages))
            .tools(tools.iter().map(provider_tool).collect::<Vec<_>>())
            .reasoning(self.effort.clone());
        if let Some(prompt) = &self.system_prompt {
            request.instructions(prompt.clone());
        }
        run_stream(self.client.clone(), request.build(), emit)
    }
}

async fn fetch_model_info(request: reqwest::RequestBuilder, model: String) -> ModelInfo {
    let mut info = ModelInfo {
        model,
        ..Default::default()
    };
    let Ok(body) = request.send().await else {
        return info;
    };
    let Ok(body) = body.json::<Value>().await else {
        return info;
    };
    let Some(data) = body["data"].as_array() else {
        return info;
    };
    let available = data
        .iter()
        .filter_map(|m| m["id"].as_str().map(String::from))
        .collect::<Vec<_>>();
    info.available = (!available.is_empty()).then_some(available);
    let Some(entry) = data.iter().find(|m| m["id"] == info.model) else {
        return info;
    };
    info.context_window = entry["context_length"]
        .as_u64()
        .or_else(|| entry["meta"]["n_ctx"].as_u64())
        .and_then(|n| u32::try_from(n).ok());
    info.efforts = entry["reasoning"]["supported_efforts"]
        .as_array()
        .and_then(|listed| {
            let efforts: Vec<Effort> = EFFORT_LEVELS
                .iter()
                .filter(|(name, _)| listed.iter().any(|v| v == name))
                .map(|(_, effort)| effort.clone())
                .collect();
            (!efforts.is_empty()).then_some(efforts)
        });
    info
}

async fn run_stream<F>(
    client: Client<OpenAIConfig>,
    request: Result<CreateResponse, OpenAIError>,
    emit: F,
) -> Result<(), String>
where
    F: Fn(StreamEvent) + Send + 'static,
{
    let request = request.map_err(|e| e.to_string())?;
    let mut stream = client
        .responses()
        .create_stream(request)
        .await
        .map_err(|e| e.to_string())?;
    while let Some(event) = stream.next().await {
        match event.map_err(|e| e.to_string())? {
            ResponseStreamEvent::ResponseOutputTextDelta(d) => emit(StreamEvent::Delta(d.delta)),
            ResponseStreamEvent::ResponseReasoningTextDelta(d) => {
                emit(StreamEvent::ReasoningDelta {
                    item_id: d.item_id,
                    text: d.delta,
                })
            }
            ResponseStreamEvent::ResponseReasoningSummaryTextDelta(d) => {
                emit(StreamEvent::ReasoningDelta {
                    item_id: d.item_id,
                    text: d.delta,
                })
            }
            ResponseStreamEvent::ResponseOutputItemDone(done) => {
                if let OutputItem::FunctionCall(call) = done.item {
                    emit(StreamEvent::ToolCall(call));
                }
            }
            ResponseStreamEvent::ResponseCompleted(done) => {
                if let Some(usage) = done.response.usage {
                    emit(StreamEvent::Usage(usage.input_tokens));
                }
            }
            ResponseStreamEvent::ResponseFailed(failed) => {
                return Err(failed.response.error.map_or_else(
                    || "model error".to_string(),
                    |e| format!("model error: {}", e.message),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

pub enum StreamEvent {
    Delta(String),
    ReasoningDelta { item_id: String, text: String },
    ToolCall(ToolCall),
    Usage(u32),
}

fn provider_tool(spec: &ToolSpec) -> Tool {
    Tool::Function(FunctionTool {
        name: spec.name.to_string(),
        description: spec.description.map(String::from),
        parameters: Some(spec.parameters.clone()),
        strict: Some(false),
        ..Default::default()
    })
}

fn content(m: &ChatMessage) -> EasyInputContent {
    if m.images.is_empty() {
        return EasyInputContent::Text(m.text.clone());
    }
    let mut parts: Vec<InputContent> = m
        .images
        .iter()
        .map(|image| {
            InputContent::InputImage(InputImageContent {
                image_url: Some(image.data_url.clone()),
                ..Default::default()
            })
        })
        .collect();
    if !m.text.is_empty() {
        parts.push(InputContent::InputText(InputTextContent {
            text: m.text.clone(),
            ..Default::default()
        }));
    }
    EasyInputContent::ContentList(parts)
}

fn build_input(messages: &[Message]) -> InputParam {
    let item = |m: &Message| {
        Some(match m {
            Message::Chat(m) if m.text.is_empty() && m.images.is_empty() => return None,
            Message::Notice(_) | Message::Error(_) => return None,
            Message::Chat(m) => InputItem::EasyMessage(EasyInputMessage {
                role: m.role,
                content: content(m),
                ..Default::default()
            }),
            Message::Thinking(t) => InputItem::Item(Item::Reasoning(ReasoningItem {
                id: Some(t.item_id.clone()),
                summary: vec![SummaryPart::SummaryText(SummaryTextContent {
                    text: t.text.clone(),
                })],
                ..Default::default()
            })),
            Message::ToolCall(call) => InputItem::Item(Item::FunctionCall(call.clone())),
            Message::ToolOutput(out) => {
                let output = match &out.output {
                    Ok(result) if !result.images.is_empty() => {
                        let mut parts = vec![InputContent::InputText(InputTextContent {
                            text: result.text.clone(),
                            ..Default::default()
                        })];
                        parts.extend(result.images.iter().map(|data_url| {
                            InputContent::InputImage(InputImageContent {
                                image_url: Some(data_url.clone()),
                                ..Default::default()
                            })
                        }));
                        FunctionCallOutput::Content(parts)
                    }
                    _ => FunctionCallOutput::Text(out.text().into_owned()),
                };
                InputItem::Item(Item::FunctionCallOutput(FunctionCallOutputItemParam {
                    call_id: Some(out.call_id.clone()),
                    output,
                    id: None,
                    status: None,
                    name: Some(out.name.clone()),
                    namespace: None,
                    caller: None,
                }))
            }
        })
    };
    InputParam::Items(messages.iter().filter_map(item).collect())
}
