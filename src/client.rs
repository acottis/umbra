use std::time::Duration;

use crate::chat::{Message, Role as ChatRole, ToolCall};
use async_openai::{
    Client,
    config::OpenAIConfig,
    types::responses::{
        CreateResponseArgs, EasyInputContent, EasyInputMessage, FunctionCallOutput,
        FunctionCallOutputItemParam, FunctionToolCall, InputItem, InputParam, Item, MessageType,
        OutputItem, Reasoning, ReasoningEffort, ReasoningItem, ResponseStreamEvent, Role,
        SummaryPart, SummaryTextContent, Tool,
    },
};
use futures::StreamExt;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

pub struct Config {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

impl Config {
    pub fn from_env() -> Self {
        let base_url =
            std::env::var("ANTHROPIC_BASE_URL").unwrap_or_else(|_| "http://localhost:8080".into());
        let base_url = base_url.trim_end_matches('/');
        let base_url = if base_url.ends_with("/v1") {
            base_url.to_string()
        } else {
            format!("{base_url}/v1")
        };
        Self {
            base_url,
            model: std::env::var("ANTHROPIC_MODEL").unwrap_or_else(|_| "qwen4-nvfp4".into()),
            api_key: std::env::var("ANTHROPIC_AUTH_TOKEN").unwrap_or_else(|_| "local".into()),
        }
    }
}

#[derive(Clone)]
pub struct LlmClient {
    client: Client<OpenAIConfig>,
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
    effort: Option<ReasoningEffort>,
    supported: Option<Vec<ReasoningEffort>>,
}

impl LlmClient {
    pub fn new(config: Config) -> Self {
        let http = reqwest::Client::new();
        let client = Client::build(
            http.clone(),
            OpenAIConfig::new()
                .with_api_key(config.api_key.clone())
                .with_api_base(config.base_url.clone()),
        );
        Self {
            client,
            http,
            base_url: config.base_url,
            api_key: config.api_key,
            model: config.model,
            effort: Some(ReasoningEffort::Max),
            supported: None,
        }
    }

    pub fn set_effort(&mut self, effort: ReasoningEffort) {
        self.effort = Some(effort);
    }

    pub fn effort(&self) -> Option<ReasoningEffort> {
        self.effort.clone()
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn supported(&self) -> Option<&[ReasoningEffort]> {
        self.supported.as_deref()
    }

    pub fn supports(&self, effort: &ReasoningEffort) -> bool {
        self.supported
            .as_ref()
            .is_none_or(|supported| supported.contains(effort))
    }

    pub async fn load_supported_efforts(&mut self) {
        let Ok(response) = self
            .http
            .get(format!("{}/models", self.base_url))
            .bearer_auth(&self.api_key)
            .timeout(Duration::from_secs(5))
            .send()
            .await
        else {
            return;
        };
        let Ok(body) = response.json::<Value>().await else {
            return;
        };
        let Some(list) = body
            .get("data")
            .and_then(Value::as_array)
            .and_then(|models| {
                models.iter().find(|m| {
                    m.get("id").and_then(Value::as_str) == Some(self.model.as_str())
                })
            })
            .and_then(|m| m.get("reasoning"))
            .and_then(|r| r.get("supported_efforts"))
            .and_then(Value::as_array)
        else {
            return;
        };
        let names: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
        let efforts: Vec<ReasoningEffort> = EFFORT_LEVELS
            .iter()
            .filter(|(name, _)| names.contains(name))
            .map(|(_, effort)| effort.clone())
            .collect();
        if !efforts.is_empty() {
            self.supported = Some(efforts);
        }
    }

    pub fn stream(
        &self,
        messages: &[Message],
        tools: Vec<Tool>,
        event_tx: UnboundedSender<ModelEvent>,
    ) -> JoinHandle<()> {
        let client = self.client.clone();
        let model = self.model.clone();
        let effort = self.effort.clone();
        let input = build_input(messages);
        tokio::spawn(async move {
            stream_response(&client, model, effort, input, tools, event_tx).await;
        })
    }
}

pub fn effort_names(supported: Option<&[ReasoningEffort]>) -> Vec<&'static str> {
    EFFORT_LEVELS
        .iter()
        .filter(|(_, effort)| supported.is_none_or(|list| list.contains(effort)))
        .map(|(name, _)| *name)
        .collect()
}

pub fn effort_usage(supported: Option<&[ReasoningEffort]>) -> String {
    format!("/reasoning <{}>", effort_names(supported).join("|"))
}

const EFFORT_LEVELS: [(&str, ReasoningEffort); 7] = [
    ("none", ReasoningEffort::None),
    ("minimal", ReasoningEffort::Minimal),
    ("low", ReasoningEffort::Low),
    ("medium", ReasoningEffort::Medium),
    ("high", ReasoningEffort::High),
    ("xhigh", ReasoningEffort::Xhigh),
    ("max", ReasoningEffort::Max),
];

pub fn parse_effort(name: &str) -> Option<ReasoningEffort> {
    let name = name.to_ascii_lowercase();
    EFFORT_LEVELS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, e)| e.clone())
}

pub fn effort_label(effort: &ReasoningEffort) -> &'static str {
    EFFORT_LEVELS
        .iter()
        .find(|(_, e)| e == effort)
        .map_or("", |(n, _)| *n)
}

pub enum ModelEvent {
    Delta(String),
    ReasoningDelta { item_id: String, text: String },
    ToolCall(ToolCall),
    Done,
    Error(String),
}

struct DoneOnDrop(UnboundedSender<ModelEvent>);

impl Drop for DoneOnDrop {
    fn drop(&mut self) {
        let _ = self.0.send(ModelEvent::Done);
    }
}

fn send_error(event_tx: &UnboundedSender<ModelEvent>, message: impl ToString) {
    let _ = event_tx.send(ModelEvent::Error(message.to_string()));
}

pub async fn stream_response(
    client: &Client<OpenAIConfig>,
    model: String,
    effort: Option<ReasoningEffort>,
    input: InputParam,
    tools: Vec<Tool>,
    event_tx: UnboundedSender<ModelEvent>,
) {
    let _done = DoneOnDrop(event_tx.clone());
    let mut builder = CreateResponseArgs::default();
    builder.model(model);
    builder.input(input);
    builder.tools(tools);
    if let Some(effort) = effort {
        builder.reasoning(Reasoning {
            effort: Some(effort),
            ..Default::default()
        });
    }
    let request = match builder.build() {
        Ok(request) => request,
        Err(e) => {
            send_error(&event_tx, e);
            return;
        }
    };
    match client.responses().create_stream(request).await {
        Ok(mut stream) => loop {
            match stream.next().await {
                Some(Ok(ResponseStreamEvent::ResponseOutputTextDelta(d))) => {
                    if event_tx.send(ModelEvent::Delta(d.delta)).is_err() {
                        break;
                    }
                }
                Some(Ok(ResponseStreamEvent::ResponseReasoningTextDelta(d))) => {
                    if event_tx
                        .send(ModelEvent::ReasoningDelta {
                            item_id: d.item_id,
                            text: d.delta,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Some(Ok(ResponseStreamEvent::ResponseReasoningSummaryTextDelta(d))) => {
                    if event_tx
                        .send(ModelEvent::ReasoningDelta {
                            item_id: d.item_id,
                            text: d.delta,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Some(Ok(ResponseStreamEvent::ResponseOutputItemDone(event))) => {
                    let OutputItem::FunctionCall(call) = event.item else {
                        continue;
                    };
                    if event_tx
                        .send(ModelEvent::ToolCall(ToolCall {
                            call_id: call.call_id,
                            name: call.name,
                            arguments: call.arguments,
                        }))
                        .is_err()
                    {
                        break;
                    }
                }
                Some(Ok(ResponseStreamEvent::ResponseFailed(event))) => {
                    let message = event.response.error.map_or_else(
                        || "model error".to_string(),
                        |e| format!("model error: {}", e.message),
                    );
                    send_error(&event_tx, message);
                    break;
                }
                Some(Err(e)) => {
                    send_error(&event_tx, e);
                    break;
                }
                None => break,
                _ => {}
            }
        },
        Err(e) => send_error(&event_tx, e),
    }
}

fn provider_role(role: ChatRole) -> Role {
    match role {
        ChatRole::User => Role::User,
        ChatRole::Assistant => Role::Assistant,
        ChatRole::Developer => Role::Developer,
    }
}

pub fn build_input(messages: &[Message]) -> InputParam {
    let items: Vec<InputItem> = messages
        .iter()
        .filter_map(|m| match m {
            Message::Chat(m) => {
                if m.is_error || m.text.is_empty() {
                    return None;
                }
                Some(InputItem::EasyMessage(EasyInputMessage {
                    r#type: MessageType::Message,
                    role: provider_role(m.role),
                    content: EasyInputContent::Text(m.text.clone()),
                    phase: None,
                }))
            }
            Message::Notice(_) => None,
            Message::Thinking(t) => Some(InputItem::Item(Item::Reasoning(ReasoningItem {
                id: Some(t.item_id.clone()),
                summary: vec![SummaryPart::SummaryText(SummaryTextContent {
                    text: t.text.clone(),
                })],
                ..Default::default()
            }))),
            Message::ToolCall(call) => {
                Some(InputItem::Item(Item::FunctionCall(FunctionToolCall {
                    call_id: call.call_id.clone(),
                    name: call.name.clone(),
                    arguments: call.arguments.clone(),
                    ..Default::default()
                })))
            }
            Message::ToolOutput(out) => Some(InputItem::Item(Item::FunctionCallOutput(
                FunctionCallOutputItemParam {
                    call_id: Some(out.call_id.clone()),
                    output: FunctionCallOutput::Text(out.output.clone()),
                    id: None,
                    status: None,
                    name: Some(out.name.clone()),
                    namespace: None,
                    caller: None,
                },
            ))),
        })
        .collect();
    InputParam::Items(items)
}
