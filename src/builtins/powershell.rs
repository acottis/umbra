use super::{Detail, run_command};
use serde::Deserialize;
use tools::{Confirm, ToolSchema};

const DEFAULT_TIMEOUT_SECS: u64 = 5;

/// Run a `powershell` command
#[derive(Deserialize, ToolSchema)]
#[tool(reason)]
pub struct Powershell {
    /// Command to run, passed as a single argument to the shell.
    command: String,
    /// Working directory to run in. Defaults to the current directory.
    cwd: Option<String>,
    /// Seconds to wait before killing the command. Defaults to 5.
    timeout_secs: Option<u64>,
}

impl Confirm for Powershell {
    type Ctx = ();
    type Output = String;
    type Detail = Detail;

    async fn run(self, _ctx: &()) -> Result<String, String> {
        run_command(
            "powershell",
            &["-NoProfile", "-NonInteractive", "-Command"],
            &self.command,
            self.cwd.as_deref(),
            self.timeout_secs,
            DEFAULT_TIMEOUT_SECS,
        )
        .await
    }
}
