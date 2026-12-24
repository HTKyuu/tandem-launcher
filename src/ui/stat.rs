//! The four numbers there are of an account, or of all together, each with a line
//! of the last minute.

use gpui::{Div, Hsla, PathBuilder, Pixels, div, point, prelude::*, px};

use super::parts::{BOLD, digits};
use super::theme::Colors;
use super::words::{KINDS, Kind, Line};

pub const NONE: &str = "Not available";
const HIGH: f32 = 30.;

#[derive(Default)]
pub struct Stats {
    lines: [Line; 4],
    /// Until then the numbers are empty.
    is_known: bool,
}

impl Stats {
    /// `value` says it for each of the four, None if it isn't known.
    pub fn add(&mut self, value: impl Fn(Kind) -> Option<f64>) {
        self.is_known = true;
        for (line, kind) in self.lines.iter_mut().zip(KINDS) {
            line.add(value(kind));
        }
    }

    pub fn clear(&mut self) {
        *self = Stats::default();
    }

    /// One tile for each. `dress` gives them their ground.
    pub fn draw(&self, c: &Colors, dress: impl Fn(Div) -> Div) -> Vec<Div> {
        let tile = |(line, kind): (&Line, Kind)| {
            let value = line.last();
            let text = match value {
                Some(value) => kind.text(value),
                None if self.is_known => NONE.to_owned(),
                None => String::new(),
            };
            let number = digits(div()).min_h(px(21.)).line_height(px(21.));
            let number = match value {
                Some(_) => number.text_size(px(15.)).font_weight(BOLD),
                None => number.text_color(c.mute),
            };
            dress(div())
                .min_w_0()
                .pt(px(9.))
                .px(px(11.))
                .pb(px(8.))
                .rounded(px(10.))
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.8))
                        .text_color(c.mute)
                        .child(kind.name()),
                )
                .child(number.child(text))
                .child(graph(line.parts(kind), c.mute))
        };
        self.lines.iter().zip(KINDS).map(tile).collect()
    }
}

fn graph(parts: Vec<Vec<(f32, f32)>>, color: Hsla) -> impl IntoElement {
    let paint =
        move |bounds: gpui::Bounds<Pixels>, _: (), window: &mut gpui::Window, _: &mut gpui::App| {
            let place = |(x, y): (f32, f32)| {
                // Room for the thickness of the line.
                let down = 1. + (1. - y) * (HIGH - 2.);
                bounds.origin + point(bounds.size.width * x, px(down))
            };
            for part in &parts {
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(place(part[0]));
                if part.len() == 1 {
                    // Alone it is a dot.
                    path.line_to(place(part[0]) + point(px(0.1), px(0.)));
                }
                for at in &part[1..] {
                    path.line_to(place(*at));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        };
    gpui::canvas(|_, _, _| (), paint)
        .w_full()
        .h(px(HIGH))
        .mt(px(4.))
}
