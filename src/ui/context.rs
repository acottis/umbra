use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    widgets::{Paragraph, Widget},
};

use crate::client::Usage;

pub struct ContextUsage {
    pub current: Option<u32>,
    pub max: Option<u32>,
    pub usage: Usage,
}

impl Widget for &ContextUsage {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width < 2 || area.height == 0 {
            return;
        }
        let mut parts = Vec::new();
        if self.usage.total() > 0 {
            parts.push(format!(
                "in {} · out {} · think {} · cache {}",
                tokens(self.usage.input_tokens),
                tokens(self.usage.output_tokens),
                tokens(self.usage.reasoning_tokens()),
                tokens(self.usage.cached_tokens()),
            ));
        }
        if let (Some(current), Some(max)) = (self.current, self.max) {
            parts.push(format!("{} / {}", tokens(current), tokens(max)));
        }
        if parts.is_empty() {
            return;
        }
        Paragraph::new(format!(" {} ", parts.join(" · ")))
            .alignment(Alignment::Right)
            .render(
                Rect::new(area.x + 1, area.bottom() - 1, area.width - 2, 1),
                buf,
            );
    }
}

fn tokens(n: u32) -> String {
    if n < 1000 {
        return n.to_string();
    }
    let (whole, tenth) = (n / 1000, (n % 1000) / 100);
    format!(
        "{whole}{}k",
        if tenth == 0 {
            String::new()
        } else {
            format!(".{tenth}")
        }
    )
}
