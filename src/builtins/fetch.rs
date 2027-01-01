use std::fmt::{self, Display, Formatter};
use std::time::Duration;

use super::{Detail, truncate};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ego_tree::iter::Edge;
use readabilityrs::Readability;
use reqwest::{
    Client, Response,
    header::{CONTENT_LENGTH, CONTENT_TYPE},
};
use scraper::{ElementRef, Html, Node};
use serde::Deserialize;
use tools::{Confirm, Output, Part, ToolSchema};

const MAX_BYTES: usize = 15 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 500 * 1024;

/// Fetch a URL with an HTTP GET and return its response body as text.
/// Images are returned as image data URLs instead.
///
/// - For general knowledge lookups, start at https://en.wikipedia.org/w/api.php.
/// - For structured facts and identifiers about an entity, start at https://www.wikidata.org/w/api.php.
/// - For instant answers on a topic, start at https://api.duckduckgo.com/?q=<query>&format=json.
/// - For web search results as plain HTML, start at https://lite.duckduckgo.com/lite/?q=<query>.
///
/// Fails on non-success status codes and content types that are neither text nor images.
#[derive(Deserialize, ToolSchema)]
#[tool(reason)]
pub struct Fetch {
    /// URL to fetch.
    url: String,
}

pub enum Fetched {
    Text(String),
    Image {
        url: String,
        mime: String,
        data_url: String,
    },
}

impl Display for Fetched {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Image { url, mime, .. } => write!(f, "Fetched '{url}' as a {mime} image."),
        }
    }
}

impl From<Fetched> for Output {
    fn from(fetched: Fetched) -> Self {
        let text = Part::Text(fetched.to_string());
        let parts = match fetched {
            Fetched::Text(_) => vec![text],
            Fetched::Image { data_url, .. } => vec![text, Part::Image(data_url)],
        };
        Self { parts }
    }
}

impl Confirm for Fetch {
    type Ctx = Client;
    type Output = Fetched;
    type Detail = Detail;

    #[inline(always)]
    fn ctx() -> Client {
        http_client()
    }

    async fn run(self, http: &Client) -> Result<Fetched, String> {
        let response = self.request(http).await?;
        match content(&response) {
            Content::Image(mime) => {
                let body = self.download(response).await?;
                Ok(Fetched::Image {
                    data_url: format!("data:{mime};base64,{}", STANDARD.encode(&body)),
                    url: self.url,
                    mime,
                })
            }
            Content::Unsupported(mime) => Err(format!(
                "could not fetch '{}': unsupported content type '{mime}'",
                self.url
            )),
            Content::Text { html } => {
                let body = self.download(response).await?;
                if body.contains(&0) {
                    return Err(format!("could not fetch '{}': not a text file", self.url));
                }
                let text = String::from_utf8_lossy(&body);
                let text = if html || text.trim_start().starts_with('<') {
                    truncate(
                        &extract_html(&self.url, &text).unwrap_or_else(|| strip_html(&text)),
                        MAX_TEXT_BYTES,
                    )
                } else {
                    truncate(&text, MAX_TEXT_BYTES)
                };
                Ok(Fetched::Text(text))
            }
        }
    }
}

impl Fetch {
    async fn download(&self, mut response: Response) -> Result<Vec<u8>, String> {
        if let Some(length) = content_length(&response)
            && length > MAX_BYTES
        {
            return Err(format!(
                "could not fetch '{}': response too large ({length} bytes)",
                self.url
            ));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| self.error(e))? {
            if body.len() + chunk.len() > MAX_BYTES {
                return Err(format!(
                    "could not fetch '{}': response too large",
                    self.url
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    async fn request(&self, http: &Client) -> Result<Response, String> {
        http.get(&self.url)
            .send()
            .await
            .map_err(|e| self.error(e))?
            .error_for_status()
            .map_err(|e| self.error(e))
    }

    fn error(&self, error: impl Display) -> String {
        format!("could not fetch '{}': {error}", self.url)
    }
}

pub fn http_client() -> Client {
    Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("umbra/0.1.0")
        .build()
        .unwrap_or_default()
}

fn extract_html(url: &str, text: &str) -> Option<String> {
    let article = Readability::new(text, Some(url), None).ok()?.parse()?;
    article
        .content
        .map(|content| strip_html(&content))
        .filter(|text| !text.is_empty())
}

fn strip_html(html: &str) -> String {
    let document = Html::parse_document(html);
    let mut out = String::with_capacity(html.len() / 2);
    let mut skip: usize = 0;
    let mut links: Vec<Option<String>> = Vec::new();
    for edge in document.root_element().traverse() {
        match edge {
            Edge::Open(node) => match node.value() {
                Node::Element(element) => match element.name() {
                    "script" | "style" | "template" | "noscript" => skip += 1,
                    "a" => links.push(
                        ElementRef::wrap(node)
                            .and_then(|element| element.attr("href"))
                            .and_then(unwrap_href),
                    ),
                    "br" | "hr" | "p" | "div" | "li" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4"
                    | "h5" | "h6" | "tr" | "table" | "section" | "article" | "header"
                    | "footer" | "nav" | "blockquote" | "pre" | "form" => out.push('\n'),
                    "td" | "th" => out.push(' '),
                    _ => {}
                },
                Node::Text(text) if skip == 0 => out.push_str(&text.text),
                _ => {}
            },
            Edge::Close(node) => {
                if let Node::Element(element) = node.value() {
                    match element.name() {
                        "script" | "style" | "template" | "noscript" => {
                            skip = skip.saturating_sub(1)
                        }
                        "a" => {
                            if let Some(Some(url)) = links.pop() {
                                out.push_str(" <");
                                out.push_str(&url);
                                out.push('>');
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    normalize_text(&out)
}

fn unwrap_href(href: &str) -> Option<String> {
    if href.starts_with('#') || href.starts_with("javascript:") || href.starts_with("mailto:") {
        return None;
    }
    if let Some(index) = href.find("uddg=") {
        let value = href[index + 5..].split('&').next()?;
        return url::form_urlencoded::parse(value.as_bytes())
            .next()
            .map(|(key, _)| key.into_owned());
    }
    Some(href.to_string())
}

fn normalize_text(text: &str) -> String {
    text.lines()
        .filter_map(|line| {
            let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
            (!line.is_empty()).then_some(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn content_length(response: &Response) -> Option<usize> {
    response
        .headers()
        .get(CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

enum Content {
    Image(String),
    Text { html: bool },
    Unsupported(String),
}

fn content(response: &Response) -> Content {
    let value = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let mime = value
        .split_once(';')
        .map_or(value, |(mime, _)| mime)
        .trim()
        .to_ascii_lowercase();
    if mime.starts_with("image/") {
        Content::Image(mime)
    } else if mime.is_empty() || is_text(&mime) {
        Content::Text {
            html: mime == "text/html",
        }
    } else {
        Content::Unsupported(mime)
    }
}

fn is_text(mime: &str) -> bool {
    mime.starts_with("text/")
        || matches!(
            mime,
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
        )
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
}
