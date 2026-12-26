use arboard::Clipboard;

use crate::chat::Image;

pub fn image() -> Option<Image> {
    let img = Clipboard::new().ok()?.get_image().ok()?;
    let mut data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut data, img.width as u32, img.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_compression(png::Compression::Fastest);
        encoder.write_header().ok()?.write_image_data(&img.bytes).ok()?;
    }
    Some(Image {
        mime: "image/png".to_string(),
        data,
    })
}