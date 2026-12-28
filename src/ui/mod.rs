mod approval;
mod context;
mod conversation;
mod input;
mod popup;
mod tabs;

pub use approval::ApprovalBar;
pub use context::ContextUsage;
pub use conversation::{Conversation, ConversationView};
pub use input::{InputBox, InputBoxState};
pub use popup::Popup;
pub use tabs::{TabAction, TabInfo, TabsBar};

use crate::{Tab, chat::Image};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Style},
    text::{Line, Span},
};

pub fn draw(
    frame: &mut Frame,
    tab: &mut Tab,
    tabs: &TabsBar,
    quit_pending: bool,
    context_window: Option<u32>,
) {
    let context = match (tab.turn.context_used(), context_window) {
        (Some(current), Some(max)) => Some((current, max)),
        _ => None,
    };
    let conversation = Conversation {
        messages: tab.chat.messages(),
        rewind: tab.rewind,
    };
    let input = InputBox {
        text: tab.input.text(),
        cursor: tab.input.cursor(),
        pending: &tab.pending_images,
        quit_pending,
        rewind: tab.rewind,
        has_selection: tab.view.has_selection(),
    };
    let inner = frame.area();
    let terminal_height = inner.height.max(3);
    let awaiting = tab.turn.awaiting_approval();
    let input_height = if awaiting {
        ApprovalBar {
            calls: tab.turn.approval_pending(),
            selected: tab.turn.approval_selected(),
        }
        .height(inner.width.saturating_sub(2), terminal_height)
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
        frame.render_widget(
            &ApprovalBar {
                calls: tab.turn.approval_pending(),
                selected: tab.turn.approval_selected(),
            },
            input_area,
        );
    } else {
        if let Some((items, selected)) = tab.completer.current() {
            let popup = Popup { items, selected };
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

fn chip_lines(images: &[Image]) -> Vec<Line<'static>> {
    images
        .iter()
        .map(|image| {
            Line::from(Span::styled(
                chip_text(image),
                Style::default().fg(Color::Magenta),
            ))
        })
        .collect()
}

fn chip_text(image: &Image) -> String {
    format!("🖼 {} ({})", image.mime, human_size(image.data.len()))
}

fn human_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}
