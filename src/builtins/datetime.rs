use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tools::{Schema, Tool};

/// Return the current date and time in UTC, formatted as ISO 8601 (RFC 3339).
#[derive(Deserialize, Schema)]
pub struct CurrentDateTime {}

impl Tool for CurrentDateTime {
    type Ctx = ();
    type Output = String;

    async fn run(self, _ctx: &()) -> Result<String, String> {
        OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|e| e.to_string())
    }
}
