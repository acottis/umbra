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
        Paragraph::new(format!(" {} / {} ", self.current, self.max))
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
