use serde::Deserialize;
use tools::{Tool, ToolSchema};

use super::{Detail, Pending, Step, ToolFuture};
use crate::chat::ToolCall;

/// Ask the user a multiple choice question and wait for their answer.
/// Use it when a decision is theirs to make. The user picks one option, or
/// may reply with their own text instead.
#[derive(Deserialize, ToolSchema)]
pub struct AskUser {
    /// The question to show the user.
    question: String,
    /// The answers the user can choose from, at most 9.
    options: Vec<String>,
}

impl AskUser {
    pub fn describe(call: &ToolCall) -> Option<String> {
        if call.name != Self::NAME {
            return None;
        }
        let ask: Self = serde_json::from_str(&call.arguments).ok()?;
        let mut text = ask.question;
        for (number, option) in ask.options.iter().enumerate() {
            text.push_str(&format!("\n{}. {option}", number + 1));
        }
        Some(text)
    }
}

impl Tool for AskUser {
    type Ctx = ();
    type Output = Step;

    async fn run(self, _ctx: &()) -> Result<Step, String> {
        if self.question.is_empty() {
            return Err("question must not be empty".to_string());
        }
        if !(1..=9).contains(&self.options.len()) {
            return Err("options must have between 1 and 9 entries".to_string());
        }
        Ok(Step::Pending(Pending {
            detail: Detail::Ask {
                question: self.question,
                options: self.options,
            },
            resume: Box::new(|answer| -> ToolFuture {
                Box::pin(std::future::ready(Ok(Step::from(answer))))
            }),
        }))
    }
}
