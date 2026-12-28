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
                Rect {
                    x: area.x + 1,
                    y: area.bottom() - 1,
                    width: area.width - 2,
                    height: 1,
                },
                buf,
            );
    }
}

fn tokens(n: u32) -> String {
    if n < 1000 {
        return n.to_string();
    }
    let (whole, tenth) = (n / 1000, (n % 1000) / 100);
    if tenth == 0 {
        format!("{whole}k")
    } else {
        format!("{whole}.{tenth}k")
    }
}
