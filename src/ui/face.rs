//! The round pictures of accounts and the ones of games. Each is made in exactly
//! the size it is drawn in. Where the next one lies over it, a piece is cut out:
//! a ring in the color of the ground would be seen over glass.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, Hsla, ImageSource, RenderImage, Rgba, Window, div, img, prelude::*, px};
use image::imageops::{self, FilterType};
use image::{Frame, RgbaImage};
use url::Url;

use super::Root;
use super::parts::BOLD;
use super::theme::Colors;
use crate::model::{Account, Game};

/// Nothing is drawn larger than this, so the rest is thrown away.
const LARGEST: u32 = 96;

#[derive(Default)]
pub struct Faces {
    pictures: HashMap<String, Picture>,
    made: HashMap<Made, Arc<RenderImage>>,
}

enum Picture {
    Loading,
    Ready(Arc<RgbaImage>),
    /// The first letter stands in its place, also while it is tried again.
    Failed(Instant),
}

/// After that long a picture that didn't come is tried again.
const AGAIN: Duration = Duration::from_secs(30);

/// Everything one looks like.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Made {
    url: Option<String>,
    /// In real pixels.
    size: u32,
    /// In thousandths of a pixel.
    radius: u32,
    ground: [u8; 4],
    bite: Option<[u32; 3]>,
}

/// A circle that is cut out: its center and its radius.
#[derive(Clone, Copy, Debug)]
pub struct Bite(pub f32, pub f32, pub f32);

pub struct Shape {
    pub size: f32,
    pub radius: f32,
    pub text: f32,
    pub ground: Hsla,
    pub bite: Option<Bite>,
}

impl Shape {
    /// The picture of an account.
    pub fn face(size: f32, c: &Colors) -> Shape {
        Shape {
            size,
            radius: size / 2.,
            text: if size < 28. { 11. } else { 12. },
            ground: c.picture,
            bite: None,
        }
    }

    /// The same on something chosen.
    pub fn on(self, ground: Hsla) -> Shape {
        Shape { ground, ..self }
    }

    pub fn bite(self, bite: Option<Bite>) -> Shape {
        Shape { bite, ..self }
    }

    pub fn game(c: &Colors) -> Shape {
        Shape {
            size: 36.,
            radius: 8.,
            text: 13.,
            ground: c.picture,
            bite: None,
        }
    }
}

impl Root {
    /// The account's round picture, or its initial. The name has to stand next to it.
    pub fn face(
        &mut self,
        account: &Account,
        shape: Shape,
        window: &Window,
        cx: &mut Context<Root>,
    ) -> gpui::Div {
        self.picture(
            &account.avatar_url,
            &account.display_name,
            shape,
            window,
            cx,
        )
    }

    pub fn game_picture(
        &mut self,
        game: &Game,
        shape: Shape,
        window: &Window,
        cx: &mut Context<Root>,
    ) -> gpui::Div {
        self.picture(&game.icon_url, &game.name, shape, window, cx)
    }

    fn picture(
        &mut self,
        url: &Option<String>,
        name: &str,
        shape: Shape,
        window: &Window,
        cx: &mut Context<Root>,
    ) -> gpui::Div {
        let url = url.as_ref().filter(|url| is_roblox_picture(url));
        if let Some(url) = url {
            match self.faces.pictures.get_mut(url) {
                None => {
                    self.faces.pictures.insert(url.clone(), Picture::Loading);
                    self.load(url.clone(), cx);
                }
                Some(Picture::Failed(since)) if since.elapsed() > AGAIN => {
                    *since = Instant::now();
                    self.load(url.clone(), cx);
                }
                Some(_) => {}
            }
        }
        let known = url.and_then(|url| self.faces.pictures.get(url));
        let picture = match known {
            Some(Picture::Ready(picture)) => Some(picture.clone()),
            _ => None,
        };
        // While it loads there is only the ground, or the letter would flash.
        let is_loading = matches!(known, Some(Picture::Loading));
        let scale = window.scale_factor();
        let bits = |value: f32| (value * scale * 1000.).round() as u32;
        let key = Made {
            url: url.filter(|_| picture.is_some()).cloned(),
            size: (shape.size * scale).round() as u32,
            radius: bits(shape.radius),
            ground: bytes(shape.ground.into()),
            bite: shape.bite.map(|Bite(x, y, r)| [x, y, r].map(bits)),
        };
        let made = self.faces.made.entry(key.clone());
        let made = made.or_insert_with(|| Arc::new(render(&key, picture.as_deref())));
        let letter = name
            .chars()
            .next()
            .map(|first| first.to_uppercase().to_string());
        div()
            .relative()
            .flex_none()
            .size(px(shape.size))
            .child(
                img(ImageSource::Render(made.clone()))
                    .absolute()
                    .top(px(-1. / scale))
                    .left(px(-1. / scale))
                    .size(px(shape.size + 2. / scale)),
            )
            .when(picture.is_none() && !is_loading, |face| {
                face.flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(shape.text))
                    .line_height(px(shape.text))
                    .font_weight(BOLD)
                    .child(div().relative().child(letter.unwrap_or("?".to_owned())))
            })
    }

    fn load(&mut self, url: String, cx: &mut Context<Root>) {
        let answer = self.backend.picture(url.clone());
        cx.spawn(async move |root, cx| {
            let file = answer.await.ok().flatten();
            let read = cx
                .background_spawn(async move { decode(&file?, LARGEST) })
                .await;
            let picture = match read {
                Some(picture) => Picture::Ready(Arc::new(picture)),
                None => Picture::Failed(Instant::now()),
            };
            // If the window is gone, nobody needs it anymore.
            let _ = root.update(cx, |root, cx| {
                root.faces.pictures.insert(url, picture);
                cx.notify();
            });
        })
        .detach();
    }

    /// Drops everything in the old colors.
    pub fn forget_faces(&mut self, cx: &mut Context<Root>) {
        for (_, made) in self.faces.made.drain() {
            // Not before the frame that still shows it is gone.
            cx.defer(move |cx| cx.drop_image(made, None));
        }
    }
}

/// Roblox's pictures only come from there.
fn is_roblox_picture(address: &str) -> bool {
    Url::parse(address).is_ok_and(|url| {
        let host = url.host_str().unwrap_or_default();
        url.scheme() == "https" && url.port().is_none() && host.ends_with(".rbxcdn.com")
    })
}

/// Not larger than `largest` on each side.
pub fn decode(file: &[u8], largest: u32) -> Option<RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(file))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let small = picture.width().max(picture.height()) <= largest;
    Some(match small {
        true => picture.to_rgba8(),
        false => picture
            .resize_to_fill(largest, largest, FilterType::CatmullRom)
            .to_rgba8(),
    })
}

fn bytes(color: Rgba) -> [u8; 4] {
    [color.r, color.g, color.b, color.a].map(|part| (part * 255.).round() as u8)
}

fn render(made: &Made, picture: Option<&RgbaImage>) -> RenderImage {
    let size = made.size.max(1);
    let picture = picture.map(|picture| {
        let filter = match picture.width() > size * 2 {
            true => FilterType::Triangle,
            false => FilterType::CatmullRom,
        };
        imageops::resize(picture, size, size, filter)
    });
    let ground = made.ground;
    let radius = made.radius as f32 / 1000.;
    let bite = made.bite.map(|bite| bite.map(|part| part as f32 / 1000.));
    // With an empty border: an edge is only soft between whole pixels if there is
    // something next to it.
    let mut image = RgbaImage::new(size + 2, size + 2);
    let inside = image.enumerate_pixels_mut().filter_map(|(x, y, pixel)| {
        let (x, y) = (x.checked_sub(1)?, y.checked_sub(1)?);
        (x < size && y < size).then_some((x, y, pixel))
    });
    for (x, y, pixel) in inside {
        let over = picture
            .as_ref()
            .map_or([0; 4], |picture| picture.get_pixel(x, y).0);
        let share = f32::from(over[3]) / 255.;
        let part = |i: usize| {
            let mixed = f32::from(over[i]) * share + f32::from(ground[i]) * (1. - share);
            mixed.round() as u8
        };
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut there = inside_round(x, y, size as f32, radius);
        if let Some([left, top, radius]) = bite {
            there = there.min((f32::hypot(x - left, y - top) - radius + 0.5).clamp(0., 1.));
        }
        // Blue comes first.
        pixel.0 = [part(2), part(1), part(0), (there * 255.).round() as u8];
    }
    RenderImage::new(vec![Frame::new(image)])
}

/// How much of the pixel around this point is inside of a square with round
/// corners, from 0 to 1.
fn inside_round(x: f32, y: f32, size: f32, radius: f32) -> f32 {
    let half = size / 2.;
    let from_edge = |at: f32| (at - half).abs() - (half - radius);
    let (across, down) = (from_edge(x), from_edge(y));
    let out = f32::hypot(across.max(0.), down.max(0.)) + across.max(down).min(0.) - radius;
    (0.5 - out).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_of_roblox_are_loaded() {
        assert!(is_roblox_picture("https://tr.rbxcdn.com/30DAY-Avatar"));
        for other in [
            "http://tr.rbxcdn.com/a",
            "https://tr.rbxcdn.com:8443/a",
            "https://rbxcdn.com.evil.example/a",
            "file:///C:/a.png",
            "nonsense",
        ] {
            assert!(!is_roblox_picture(other), "{other}");
        }
    }

    #[test]
    fn a_circle_has_soft_edges_and_a_piece_missing() {
        let made = Made {
            url: None,
            size: 24,
            radius: 12_000,
            ground: [10, 20, 30, 255],
            bite: Some([28_000, 12_000, 14_000]),
        };
        let image = render(&made, None);
        let bytes = image.as_bytes(0).unwrap();
        let pixel = |x: usize, y: usize| &bytes[((y + 1) * 26 + x + 1) * 4..][..4];
        assert_eq!(pixel(8, 12), [30, 20, 10, 255]);
        assert_eq!(pixel(0, 0)[3], 0);
        assert_eq!(pixel(22, 12)[3], 0);
    }

    #[test]
    fn a_broken_file_is_no_picture() {
        assert!(decode(b"not a picture", LARGEST).is_none());
        let mut file = std::io::Cursor::new(Vec::new());
        let wide = RgbaImage::from_pixel(150, 150, image::Rgba([1, 2, 3, 255]));
        wide.write_to(&mut file, image::ImageFormat::Png).unwrap();
        assert_eq!(decode(file.get_ref(), LARGEST).unwrap().width(), LARGEST);
    }
}
