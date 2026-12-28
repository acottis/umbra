use std::fmt::Display;
use std::time::Duration;

use reqwest::{Client, Response, header::CONTENT_TYPE};
use serde::Deserialize;
use tools::Tool;

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CHARS: usize = 1024 * 1024;

/// Fetch a URL with an HTTP GET and return its response body as text.
///
/// - For general knowledge lookups, start at https://en.wikipedia.org/w/api.php.
/// - For web searches, start at https://api.duckduckgo.com/?q=<query>&format=json.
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
        check_content_type(&self.url, &response)?;
        let body = response.bytes().await.map_err(|e| self.error(e))?;
        if body.contains(&0) {
            return Err(format!("could not fetch '{}': not a text file", self.url));
        }
        let text = String::from_utf8_lossy(&body);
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

fn check_content_type(url: &str, response: &Response) -> Result<(), String> {
    let Some(value) = response.headers().get(CONTENT_TYPE) else {
        return Ok(());
    };
    let Ok(value) = value.to_str() else {
        return Ok(());
    };
    if is_text_content_type(value) {
        Ok(())
    } else {
        Err(format!(
            "could not fetch '{url}': unsupported content type '{value}'"
        ))
    }
}

fn is_text_content_type(content_type: &str) -> bool {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    mime.starts_with("text/")
        || matches!(
            mime.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
        )
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
}
