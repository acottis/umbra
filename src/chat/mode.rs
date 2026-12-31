use tools::{ToolRegistry, ToolSpec};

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

    pub fn specs<'a>(&self, registry: &'a ToolRegistry) -> &'a [ToolSpec] {
        if self.enabled { registry.specs() } else { &[] }
    }

    pub fn instruction(&self) -> String {
        if !self.enabled {
            return "Tools have been disabled.".to_string();
        }
        let tools = "Tools are available.\nOnly use the `shell_command` tool if other tools cannot complete the task.";
        let Ok(pwd) = std::env::current_dir() else {
            return tools.to_string();
        };
        format!("{tools}\nCurrent working directory: {}", pwd.display())
    }
}
