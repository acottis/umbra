use super::{Detail, run_command};
use serde::Deserialize;
use tools::{Confirm, ToolSchema};

const DEFAULT_TIMEOUT_SECS: u64 = 10;

/// Run a `sh` command.
#[derive(Deserialize, ToolSchema)]
#[tool(reason)]
pub struct Shell {
    /// Working directory to run in. Defaults to the current directory.
    cwd: Option<String>,
    /// Command to run, passed as a single argument to the shell.
    command: String,
    /// Seconds to wait before killing the command. Defaults to 10.
    timeout_secs: Option<u64>,
}

impl Confirm for Shell {
    type Ctx = ();
    type Output = String;
    type Detail = Detail;

    async fn run(self, _ctx: &()) -> Result<String, String> {
        run_command(
            "sh",
            &["-c"],
            &self.command,
            self.cwd.as_deref(),
            self.timeout_secs,
            DEFAULT_TIMEOUT_SECS,
        )
        .await
    }
}
