use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    widgets::{Paragraph, Widget},
};

pub struct ContextUsage {
    pub current: u32,
    pub max: u32,
}

impl Widget for &ContextUsage {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width < 2 || area.height == 0 {
            return;
        }
        Paragraph::new(format!(" {} / {} ", tokens(self.current), tokens(self.max)))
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
