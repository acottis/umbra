mod conversation;
mod input;
mod popup;
mod tabs;

pub use conversation::{Conversation, ConversationView};
pub use input::InputBox;
pub use popup::Popup;
pub use tabs::{TabAction, TabInfo, TabsBar};

use crate::chat::Image;
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Style},
    text::{Line, Span},
};

pub fn draw(
    frame: &mut Frame,
    view: &mut ConversationView,
    tabs: &TabsBar,
    conversation: &Conversation,
    input: &InputBox,
    popup: Option<Popup>,
) {
    let inner = frame.area();
    let terminal_height = inner.height.max(3);
    let input_height = input.height(inner.width.saturating_sub(2) as usize, terminal_height);
    let [tab_area, conv_area, input_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(input_height),
    ])
    .areas(inner);
    frame.render_widget(tabs, tab_area);
    frame.render_stateful_widget(conversation, conv_area, view);
    if let Some(popup) = &popup {
        frame.render_widget(popup, conv_area);
    }
    frame.render_widget(input, input_area);
    if let Some(position) = input.cursor_position(input_area) {
        frame.set_cursor_position(position);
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
