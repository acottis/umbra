use std::process::Stdio;
use std::time::Duration;

use super::truncate;
use serde::Deserialize;
use tokio::{process::Command, time::timeout};
use tools::{Tool, ToolResult, ToolSchema};

const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 5;

/// Run a `powershell` command
#[derive(Deserialize, ToolSchema)]
#[tool(approval)]
pub struct Powershell {
    /// Command to run, passed as a single argument to the shell.
    command: String,
    /// Working directory to run in. Defaults to the current directory.
    cwd: Option<String>,
    /// Seconds to wait before killing the command. Defaults to 5.
    timeout_secs: Option<u64>,
}

impl Tool for Powershell {
    type Ctx = ();

    async fn run(self, _ctx: &()) -> Result<ToolResult, String> {
        let mut command = Command::new("powershell");
        command
            .arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-Command")
            .arg(&self.command)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &self.cwd {
            command.current_dir(cwd);
        }
        let child = command
            .spawn()
            .map_err(|e| format!("could not run '{}': {e}", self.command))?;
        let duration = Duration::from_secs(self.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS));
        let output = match timeout(duration, child.wait_with_output()).await {
            Ok(Ok(output)) => output,
            Ok(Err(e)) => return Err(format!("could not run '{}': {e}", self.command)),
            Err(_) => {
                return Err(format!(
                    "command timed out after {}s: {}",
                    duration.as_secs(),
                    self.command
                ));
            }
        };
        let mut text = format!("exit code: {}", output.status.code().unwrap_or(-1));
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stdout.is_empty() {
            text.push_str("\nstdout:\n");
            text.push_str(&stdout);
        }
        if !stderr.is_empty() {
            text.push_str("\nstderr:\n");
            text.push_str(&stderr);
        }
        Ok(ToolResult::text(truncate(&text, MAX_OUTPUT_BYTES)))
    }
}
