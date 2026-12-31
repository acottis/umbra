use std::path::PathBuf;

use serde::Deserialize;
use serde_json::json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::chat::Message;
use crate::paths::home_dir;

const VERSION: u32 = 2;

#[derive(Deserialize)]
pub struct Session {
    version: u32,
    pub messages: Vec<Message>,
}

fn dir() -> Result<PathBuf, String> {
    home_dir()
        .map(|home| home.join(".umbra").join("sessions"))
        .ok_or_else(|| "no home directory".to_string())
}

fn path(name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return Err(format!("invalid session name: {name}"));
    }
    Ok(dir()?.join(format!("{name}.json")))
}

pub fn names() -> Vec<String> {
    let Ok(entries) = dir().and_then(|dir| std::fs::read_dir(dir).map_err(|e| e.to_string()))
    else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_string()))
        .collect();
    names.sort();
    names
}

pub fn timestamp_name() -> String {
    let now = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "session".to_string());
    now.chars().take(19).collect::<String>().replace(':', "-")
}

pub fn save(name: &str, messages: &[Message]) -> Result<PathBuf, String> {
    let path = path(name)?;
    let session = json!({
        "version": VERSION,
        "messages": messages,
    });
    let text = serde_json::to_string_pretty(&session).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir()?).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub fn load(name: &str) -> Result<Session, String> {
    let path = path(name)?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let session: Session =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if session.version != VERSION {
        return Err(format!(
            "{}: unsupported session version {}",
            path.display(),
            session.version
        ));
    }
    Ok(session)
}
