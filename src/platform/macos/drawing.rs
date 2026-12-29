//! On Windows a hidden client can stop to draw and has to be woken. Nobody has seen
//! that on macOS, so there is nothing to keep going.

#[derive(Default)]
pub struct Drawing;

impl Drawing {
    pub fn keep(&mut self, _: &[u32]) {}
}
