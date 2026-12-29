//! What the app needs from Windows besides its window.

pub mod autostart;
pub mod desk;
pub mod glass;
pub mod message;
pub mod window;

/// A text for Windows, with the zero at its end.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
