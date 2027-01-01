use std::process::Stdio;
use std::time::Duration;

use tokio::{process::Command, time::timeout};

use super::truncate;

const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

pub async fn run_command(
    program: &str,
    args: &[&str],
    command: &str,
    cwd: Option<&str>,
    timeout_secs: Option<u64>,
    default_timeout_secs: u64,
) -> Result<String, String> {
    let mut process = Command::new(program);
    process
        .args(args)
        .arg(command)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    let child = process
        .spawn()
        .map_err(|e| format!("could not run '{command}': {e}"))?;
    let duration = Duration::from_secs(timeout_secs.unwrap_or(default_timeout_secs));
    let output = match timeout(duration, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return Err(format!("could not run '{command}': {e}")),
        Err(_) => {
            return Err(format!(
                "command timed out after {}s: {command}",
                duration.as_secs()
            ));
        }
    };
    let code = output.status.code().unwrap_or(-1);
    let stdout = truncate(&String::from_utf8_lossy(&output.stdout), MAX_OUTPUT_BYTES);
    let stderr = truncate(&String::from_utf8_lossy(&output.stderr), MAX_OUTPUT_BYTES);
    let mut text = format!("exit code: {code}");
    if !stdout.is_empty() {
        text.push_str(&format!("\nstdout:\n{stdout}"));
    }
    if !stderr.is_empty() {
        text.push_str(&format!("\nstderr:\n{stderr}"));
    }
    if code == 0 { Ok(text) } else { Err(text) }
}
