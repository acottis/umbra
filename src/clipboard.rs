use std::io::Read;

use crate::chat::Image;
use wl_clipboard_rs::paste::{get_contents, ClipboardType, MimeType, Seat};

pub fn image() -> Option<Image> {
    let (mut pipe, mime) = get_contents(
        ClipboardType::Regular,
        Seat::Unspecified,
        MimeType::Specific("image/png"),
    )
    .ok()?;
    let mut data = Vec::new();
    pipe.read_to_end(&mut data).ok()?;
    Some(Image { mime, data })
}