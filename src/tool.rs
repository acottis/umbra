use std::fs;

use async_openai::types::responses::{FunctionTool, Tool};
use serde::Deserialize;
use serde_json::json;

use crate::skills::SkillRegistry;

const LOAD_SKILL: &str = "load_skill";
const OPEN_FILE: &str = "open_file";

#[derive(Deserialize)]
struct LoadSkillArgs {
    name: String,
}

#[derive(Deserialize)]
struct OpenFileArgs {
    path: String,
}

pub struct ToolRegistry {
    tools: Vec<Tool>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        let skills = Tool::Function(FunctionTool {
            name: LOAD_SKILL.to_string(),
            description: None,
            parameters: Some(json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Name of the skill to load.",
                    },
                },
                "required": ["name"],
            })),
            strict: Some(false),
            ..Default::default()
        });
        let open_file = Tool::Function(FunctionTool {
            name: OPEN_FILE.to_string(),
            description: Some(
                "Open a file when given a full path and return its contents.".to_string(),
            ),
            parameters: Some(json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Full path of the file to open.",
                    },
                },
                "required": ["path"],
            })),
            strict: Some(false),
            ..Default::default()
        });
        Self {
            tools: vec![skills, open_file],
        }
    }

    pub fn definitions(&self) -> Vec<Tool> {
        self.tools.clone()
    }

    pub fn execute(&self, name: &str, arguments: &str, skills: &mut SkillRegistry) -> String {
        match name {
            LOAD_SKILL => match serde_json::from_str::<LoadSkillArgs>(arguments) {
                Ok(args) => skills.activate(&args.name),
                Err(e) => format!("error: invalid arguments: {e}"),
            },
            OPEN_FILE => match serde_json::from_str::<OpenFileArgs>(arguments) {
                Ok(args) => match fs::read_to_string(&args.path) {
                    Ok(contents) => contents,
                    Err(e) => format!("error: could not read '{}': {e}", args.path),
                },
                Err(e) => format!("error: invalid arguments: {e}"),
            },
            other => format!("error: unknown tool '{other}'"),
        }
    }
}
