mod approval;
mod chips;
mod context;
mod conversation;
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
pub use tabs::{TabAction, TabInfo, TabsBar, tab_action};

use crate::tab::Tab;
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
};

pub fn draw(
    frame: &mut Frame,
    tab: &mut Tab,
    tabs: &TabsBar,
    quit_pending: bool,
    highlighter: &Highlighter,
) {
    let context = match (tab.turn.context_used(), tab.model.context_window()) {
        (Some(current), Some(max)) => Some((current, max)),
        _ => None,
    };
    let conversation = Conversation {
        messages: tab.chat.messages(),
        rewind: tab.rewind,
        highlighter,
    };
    let input = InputBox {
        text: tab.input.text(),
        cursor: tab.input.cursor(),
        pending: &tab.pending_images,
        quit_pending,
        rewind: tab.rewind,
        has_selection: tab.view.has_selection(),
        mode: tab.chat.tools.label(),
        model: tab.model.name(),
        effort: tab.model.effort_label(),
    };
    let inner = frame.area();
    let terminal_height = inner.height.max(3);
    let awaiting = tab.turn.awaiting_approval();
    let approval = ApprovalBar {
        calls: tab.turn.approval_pending(),
        selected: tab.turn.approval_selected(),
        comment: &tab.turn.comment,
        highlighter,
    };
    let input_height = if awaiting {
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
    if awaiting {
        tab.input_state.cursor = None;
        frame.render_widget(&approval, input_area);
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
}
