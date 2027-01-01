use crate::builtins::{Registry, ToolSpec};

#[derive(Default)]
pub struct Tools {
    enabled: bool,
}

impl Tools {
    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
    }

    pub fn label(&self) -> &'static str {
        if self.enabled { "agent" } else { "ask" }
    }

    pub fn specs<'a>(&self, registry: &'a Registry) -> &'a [ToolSpec] {
        if self.enabled { registry.specs() } else { &[] }
    }

    pub fn instruction(&self) -> String {
        let tools = if self.enabled {
            "Tools are available.\nOnly use the `shell_command` tool if other tools cannot complete the task."
        } else {
            "Tools have been disabled, check the active tool list before trying to call any."
        };
        match std::env::current_dir() {
            Ok(dir) => format!("{tools}\nCurrent working directory: {}", dir.display()),
            Err(_) => tools.to_string(),
        }
    }
}
