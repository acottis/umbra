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

use crate::tab::Tab;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::Block,
};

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
    let context = match (tab.turn.context_used(), tab.model.context_window()) {
        (Some(current), Some(max)) => Some((current, max)),
        _ => None,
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
    let input_height = if let Some(approval) = &approval {
        approval.height(inner.width.saturating_sub(2), terminal_height)
    } else {
        input.height(inner.width.saturating_sub(2) as usize, terminal_height)
    };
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
    if let Some((current, max)) = context {
        frame.render_widget(&ContextUsage { current, max }, input_area);
    }
    tab_area
}
