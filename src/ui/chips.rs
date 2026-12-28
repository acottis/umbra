use crate::chat::Image;
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

pub fn chip_lines(images: &[Image]) -> Vec<Line<'static>> {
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
