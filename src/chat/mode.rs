use ratatui::style::Color;

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    Agent,
    #[default]
    Ask,
    Plan,
}

#[derive(Default)]
pub struct Tools {
    mode: Mode,
}

impl Tools {
    pub fn toggle(&mut self) {
        self.mode = match self.mode {
            Mode::Agent => Mode::Plan,
            Mode::Ask => Mode::Agent,
            Mode::Plan => Mode::Ask,
        };
    }

    pub fn label(&self) -> &'static str {
        match self.mode {
            Mode::Agent => "agent",
            Mode::Ask => "ask",
            Mode::Plan => "plan",
        }
    }

    pub fn color(&self) -> Color {
        match self.mode {
            Mode::Agent => Color::Green,
            Mode::Ask => Color::DarkGray,
            Mode::Plan => Color::Magenta,
        }
    }

    pub fn allowed(&self, name: &str) -> bool {
        match self.mode {
            Mode::Agent => true,
            Mode::Ask => false,
            Mode::Plan => matches!(name, "ask_user" | "read_file" | "glob" | "current_datetime"),
        }
    }

    pub fn instruction(&self) -> String {
        let tools = match self.mode {
            Mode::Plan => {
                "Plan mode is active. Only read-only tools are available: `read_file`, `glob`, `ask_user`, and `current_datetime`. Discuss the plan with the user and do not make changes yet."
            }
            Mode::Agent => {
                "Tools are available.\nOnly use the `shell_command` tool if other tools cannot complete the task."
            }
            Mode::Ask => {
                "Tools have been disabled, check the active tool list before trying to call any."
            }
        };
        match std::env::current_dir() {
            Ok(dir) => format!("{tools}\nCurrent working directory: {}", dir.display()),
            Err(_) => tools.to_string(),
        }
    }
}
