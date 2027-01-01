use crate::chat::ToolCall;
use crate::tab::Tab;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::Block,
};

mod approval;
mod chips;
mod context;
mod conversation;
mod diff;
mod highlight;
mod input;
mod popup;
mod tabs;

pub use approval::ApprovalBar;
pub use chips::chip_lines;
pub use context::ContextUsage;
pub use conversation::{Conversation, ConversationView};
pub use highlight::{Highlighter, MarkdownState};
pub use input::{InputBox, InputBoxState};
pub use popup::Popup;
pub use tabs::{TabAction, TabInfo, TabsBar, tab_action, tab_action_at};

pub const SHELL_TOOL: &str = if cfg!(windows) { "powershell" } else { "shell" };
pub const SHELL_SYNTAX: &str = if cfg!(windows) { "ps1" } else { "sh" };

pub fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}
pub fn magenta_bold() -> Style {
    Style::default().fg(Color::Magenta).bold()
}
pub fn selected_style() -> Style {
    Style::default().bg(Color::DarkGray).bold()
}

pub fn argument(call: &ToolCall, key: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(&call.arguments)
        .ok()?
        .get(key)?
        .as_str()
        .map(str::to_owned)
}

pub fn shell_command(call: &ToolCall) -> Option<(&'static str, String)> {
    if call.name != SHELL_TOOL {
        return None;
    }
    Some((SHELL_SYNTAX, argument(call, "command")?))
}

fn bordered_yellow() -> Block<'static> {
    Block::bordered().border_style(Style::default().fg(Color::Yellow))
}

fn status_title(mode: &str, color: Color, model: &str, effort: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {mode} "), Style::default().fg(color)),
        Span::raw(format!("· {model} · {effort} ")),
    ])
    .right_aligned()
}

pub fn draw(
    frame: &mut Frame,
    tab: &mut Tab,
    tabs: &TabsBar,
    quit_pending: bool,
    highlighter: &Highlighter,
) -> Rect {
    let context = ContextUsage {
        current: tab.turn.context_used(),
        max: tab.model.context_window(),
        usage: tab.turn.usage(),
    };
    let conversation = Conversation {
        messages: tab.chat.messages(),
        rewind: tab.rewind,
        highlighter,
    };
    let mode = tab.chat.tools.label();
    let color = tab.chat.tools.color();
    let model = tab.model.name();
    let effort = tab.model.effort_label();
    let input = InputBox {
        text: tab.input.text(),
        cursor: tab.input.cursor(),
        pending: &tab.pending_images,
        quit_pending,
        rewind: tab.rewind,
        has_selection: tab.view.has_selection(),
        mode,
        color,
        model,
        effort,
    };
    let inner = frame.area();
    let terminal_height = inner.height.max(3);
    let approval = ApprovalBar::new(&tab.turn.approval, highlighter, mode, color, model, effort);
    let input_height = approval.as_ref().map_or_else(
        || input.height(inner.width.saturating_sub(2) as usize, terminal_height),
        |approval| approval.height(inner.width.saturating_sub(2), terminal_height),
    );
    let [tab_area, conv_area, input_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(input_height),
    ])
    .areas(inner);
    frame.render_widget(tabs, tab_area);
    frame.render_stateful_widget(&conversation, conv_area, &mut tab.view);
    if let Some(approval) = approval {
        tab.input_state.cursor = None;
        frame.render_widget(approval, input_area);
    } else {
        if let Some(completion) = tab.completer.current() {
            let popup = Popup {
                items: &completion.matches,
                selected: completion.selected,
            };
            frame.render_widget(&popup, conv_area);
        }
        frame.render_stateful_widget(&input, input_area, &mut tab.input_state);
        if let Some(position) = tab.input_state.cursor {
            frame.set_cursor_position(position);
        }
    }
    frame.render_widget(&context, input_area);
    tab_area
}
