use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tools::{Tool, ToolResult};

/// Return the current date and time in UTC, formatted as ISO 8601 (RFC 3339).
#[derive(Deserialize, Tool)]
pub struct CurrentDateTime {}

impl CurrentDateTime {
    async fn run(self, _ctx: &()) -> Result<ToolResult, String> {
        Ok(ToolResult::text(
            OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .map_err(|e| e.to_string())?,
        ))
    }
}
