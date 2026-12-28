use std::fmt::Display;
use std::time::Duration;

use ego_tree::iter::Edge;
use readabilityrs::Readability;
use reqwest::{
    Client, Response,
    header::{CONTENT_LENGTH, CONTENT_TYPE},
};
use scraper::{ElementRef, Html, Node};
use serde::Deserialize;
use tools::Tool;

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_CHARS: usize = 1024 * 1024;
const MIN_ARTICLE_CHARS: usize = 200;

/// Fetch a URL with an HTTP GET and return its response body as text.
///
/// - For general knowledge lookups, start at https://en.wikipedia.org/w/api.php.
/// - For structured facts and identifiers about an entity, start at https://www.wikidata.org/w/api.php.
/// - For instant answers on a topic, start at https://api.duckduckgo.com/?q=<query>&format=json.
/// - For web search results as plain HTML, start at https://lite.duckduckgo.com/lite/?q=<query>.
///
/// Fails on non-success status codes and non-text content types.
#[derive(Deserialize, Tool)]
pub struct Fetch {
    /// URL to fetch.
    url: String,
}

impl Fetch {
    async fn run(self) -> Result<String, String> {
        let response = self.request().await?;
        let mime = mime_type(&response);
        if let Some(mime) = &mime
            && !is_text(mime)
        {
            return Err(format!(
                "could not fetch '{}': unsupported content type '{mime}'",
                self.url
            ));
        }
        if let Some(length) = content_length(&response)
            && length > MAX_BYTES
        {
            return Err(format!(
                "could not fetch '{}': response too large ({length} bytes)",
                self.url
            ));
        }
        let body = response.bytes().await.map_err(|e| self.error(e))?;
        if body.contains(&0) {
            return Err(format!("could not fetch '{}': not a text file", self.url));
        }
        let text = String::from_utf8_lossy(&body).into_owned();
        let text = if mime.as_deref() == Some("text/html") {
            extract_html(&self.url, &text).unwrap_or_else(|| strip_html(&text))
        } else {
            text
        };
        Ok(text.chars().take(MAX_CHARS).collect())
    }

    async fn request(&self) -> Result<Response, String> {
        let client = Client::builder()
            .timeout(TIMEOUT)
            .user_agent("umbra/0.1.0")
            .build()
            .map_err(|e| self.error(e))?;
        client
            .get(&self.url)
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

fn extract_html(url: &str, text: &str) -> Option<String> {
    let article = Readability::new(text, Some(url), None).ok()?.parse()?;
    if article.length < MIN_ARTICLE_CHARS {
        return None;
    }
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
                    | "h5" | "h6" | "tr" | "table" | "section" | "article" | "header" | "footer"
                    | "nav" | "blockquote" | "pre" | "form" => out.push('\n'),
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

fn mime_type(response: &Response) -> Option<String> {
    let value = response.headers().get(CONTENT_TYPE)?.to_str().ok()?;
    let mime = value
        .split_once(';')
        .map(|(mime, _)| mime)
        .unwrap_or(value)
        .trim()
        .to_ascii_lowercase();
    (!mime.is_empty()).then_some(mime)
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
