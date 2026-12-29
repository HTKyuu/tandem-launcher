//! Added for Tandem Launcher, not part of GPUI itself: what is painted can be
//! made smaller and moved as a whole, and text and icons can have a glow.

use crate::{
    Bounds, ContentMask, DevicePixels, Hsla, Pixels, Point, Primitive, Scene, ScaledPixels, Size,
    SpriteAnimation, TransformationMatrix, Window, point, px,
};

/// Puts one empty pixel around a glyph. `size` is the one with it.
pub(crate) fn with_border(size: Size<DevicePixels>, glyph: Vec<u8>) -> Vec<u8> {
    let (wide, high) = (size.width.0.max(0) as usize, size.height.0.max(0) as usize);
    let (inner_wide, inner_high) = (wide.saturating_sub(2), high.saturating_sub(2));
    let inside = inner_wide * inner_high;
    // One byte for each pixel or four.
    if inside == 0 || glyph.len() % inside != 0 {
        return glyph;
    }
    let depth = glyph.len() / inside;
    let mut all = vec![0; wide * high * depth];
    for (row, line) in glyph.chunks_exact(inner_wide * depth).enumerate() {
        let start = ((row + 1) * wide + 1) * depth;
        all[start..start + line.len()].copy_from_slice(line);
    }
    all
}

/// How everything painted inside [`Window::with_drawn`] is changed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drawn {
    scale: f32,
    offset: Point<ScaledPixels>,
    /// What cuts off the outside, and so doesn't move along.
    outer_mask: ContentMask<ScaledPixels>,
}

impl Drawn {
    fn point(&self, at: Point<ScaledPixels>) -> Point<ScaledPixels> {
        point(at.x * self.scale + self.offset.x, at.y * self.scale + self.offset.y)
    }

    fn bounds(&self, bounds: &mut Bounds<ScaledPixels>) {
        bounds.origin = self.point(bounds.origin);
        bounds.size = bounds.size.map(|side| side * self.scale);
    }

    fn mask(&self, mask: &mut ContentMask<ScaledPixels>) {
        if *mask != self.outer_mask {
            self.bounds(&mut mask.bounds);
            mask.bounds = mask.bounds.intersect(&self.outer_mask.bounds);
        }
    }

    /// Next to a sprite, others are in the same texture. Between whole pixels the
    /// outermost half of one would show a bit of them.
    fn trim(&self, mask: &mut ContentMask<ScaledPixels>, sprite: Bounds<ScaledPixels>) {
        let is_whole = |at: ScaledPixels| (at.0 - at.0.round()).abs() < 0.01;
        if self.scale == 1. && is_whole(self.offset.x) && is_whole(self.offset.y) {
            return;
        }
        let half = ScaledPixels(0.5 * self.scale);
        mask.bounds = mask.bounds.intersect(&Bounds {
            origin: sprite.origin.map(|at| at + half),
            size: sprite.size.map(|side| side - half - half),
        });
    }

    fn matrix(&self) -> TransformationMatrix {
        TransformationMatrix {
            rotation_scale: [[self.scale, 0.], [0., self.scale]],
            translation: [self.offset.x.0, self.offset.y.0],
        }
    }

    /// The same turn of a sprite, but around where it is drawn now.
    fn turned(&self, turn: TransformationMatrix) -> TransformationMatrix {
        if turn == TransformationMatrix::unit() {
            return turn;
        }
        let back = TransformationMatrix {
            rotation_scale: [[1. / self.scale, 0.], [0., 1. / self.scale]],
            translation: [-self.offset.x.0 / self.scale, -self.offset.y.0 / self.scale],
        };
        self.matrix().compose(turn).compose(back)
    }

    pub(crate) fn apply(&self, primitive: &mut Primitive) {
        let scale = self.scale;
        match primitive {
            Primitive::Quad(quad) => {
                self.bounds(&mut quad.bounds);
                self.mask(&mut quad.content_mask);
                quad.corner_radii = quad.corner_radii.map(|radius| *radius * scale);
                quad.border_widths = quad.border_widths.map(|width| *width * scale);
            }
            Primitive::Shadow(shadow) => {
                self.bounds(&mut shadow.bounds);
                self.bounds(&mut shadow.shape_bounds);
                self.mask(&mut shadow.content_mask);
                shadow.blur_radius = shadow.blur_radius * scale;
                shadow.corner_radii = shadow.corner_radii.map(|radius| *radius * scale);
                shadow.shape_corner_radii =
                    shadow.shape_corner_radii.map(|radius| *radius * scale);
            }
            Primitive::Underline(underline) => {
                self.bounds(&mut underline.bounds);
                self.mask(&mut underline.content_mask);
                underline.thickness = underline.thickness * scale;
            }
            Primitive::MonochromeSprite(sprite) => {
                self.bounds(&mut sprite.bounds);
                self.mask(&mut sprite.content_mask);
                if sprite.transformation == TransformationMatrix::unit() {
                    self.trim(&mut sprite.content_mask, sprite.bounds);
                }
                sprite.transformation = self.turned(sprite.transformation);
            }
            Primitive::SubpixelSprite(sprite) => {
                self.bounds(&mut sprite.bounds);
                self.mask(&mut sprite.content_mask);
                if sprite.transformation == TransformationMatrix::unit() {
                    self.trim(&mut sprite.content_mask, sprite.bounds);
                }
                sprite.transformation = self.turned(sprite.transformation);
            }
            Primitive::PolychromeSprite(sprite) => {
                self.bounds(&mut sprite.bounds);
                self.mask(&mut sprite.content_mask);
                self.trim(&mut sprite.content_mask, sprite.bounds);
                sprite.corner_radii = sprite.corner_radii.map(|radius| *radius * scale);
            }
            // A path is changed before it is cut into tiles, see `paint_path`.
            Primitive::Path(_) | Primitive::Surface(_) | Primitive::NativeView(_) => {}
        }
    }

    pub(crate) fn animation(&self, animation: &mut SpriteAnimation, scale_factor: f32) {
        let center = self.point(animation.center.scale(scale_factor));
        animation.center = center.map(|at| px(at.0 / scale_factor));
    }

    /// For a path: its scale, its way in logical pixels, and what cuts it off.
    pub(crate) fn path(
        &self,
        mask: ContentMask<Pixels>,
        scale_factor: f32,
    ) -> (f32, Point<f32>, ContentMask<Pixels>) {
        let mut mask = mask.scale(scale_factor);
        let outer = self.outer_mask.bounds;
        // Not rounded to whole pixels, so it never equals the outer one exactly.
        let same = (mask.bounds.origin.x - outer.origin.x).0.abs() < 1.
            && (mask.bounds.origin.y - outer.origin.y).0.abs() < 1.
            && (mask.bounds.size.width - outer.size.width).0.abs() < 2.
            && (mask.bounds.size.height - outer.size.height).0.abs() < 2.;
        if !same {
            self.bounds(&mut mask.bounds);
            mask.bounds = mask.bounds.intersect(&self.outer_mask.bounds);
        }
        let logical = |value: ScaledPixels| px(value.0 / scale_factor);
        (
            self.scale,
            point(self.offset.x.0 / scale_factor, self.offset.y.0 / scale_factor),
            ContentMask {
                bounds: Bounds {
                    origin: mask.bounds.origin.map(logical),
                    size: mask.bounds.size.map(logical),
                },
            },
        )
    }
}

/// How far the glow around text and icons reaches, and how strong it is there.
const GLOW: [(f32, usize, f32); 3] = [(1., 8, 0.42), (2., 12, 0.2), (3.2, 12, 0.07)];

/// The places in which something is painted once more for its glow.
pub(crate) fn glow_places() -> impl Iterator<Item = (Point<f32>, f32)> {
    GLOW.into_iter().rev().flat_map(|(far, count, strength)| {
        (0..count).map(move |nth| {
            let angle = nth as f32 / count as f32 * std::f32::consts::TAU;
            (point(angle.cos() * far, angle.sin() * far), strength)
        })
    })
}

impl Window {
    /// Paints what `f` paints, but scaled around `origin` and then moved by `by`.
    /// Only what is seen changes: the layout, and where the pointer hits, stay.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn with_drawn<R>(
        &mut self,
        scale: f32,
        origin: Point<Pixels>,
        by: Point<Pixels>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint();
        if scale == 1. && by == Point::default() {
            return f(self);
        }
        let factor = self.scale_factor();
        let offset = (origin * (1. - scale) + by).scale(factor);
        let outer_mask = self.snapped_content_mask();
        let before = self.next_frame.scene.drawn;
        let drawn = match before {
            None => Drawn { scale, offset, outer_mask },
            Some(outer) => Drawn {
                scale: outer.scale * scale,
                offset: outer.point(offset),
                outer_mask: outer.outer_mask,
            },
        };
        self.next_frame.scene.drawn = Some(drawn);
        let result = f(self);
        self.next_frame.scene.drawn = before;
        result
    }

    /// Paints what `f` paints with less opacity.
    pub fn with_opacity<R>(&mut self, opacity: f32, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_element_opacity(Some(opacity), f)
    }

    /// Gives all text and icons that `f` paints a glow in this color.
    pub fn with_glow<R>(&mut self, glow: Option<Hsla>, f: impl FnOnce(&mut Self) -> R) -> R {
        let before = std::mem::replace(&mut self.glow, glow);
        let result = f(self);
        self.glow = before;
        result
    }

    /// The mouse doesn't find anything that `f` prepaints, only what is below it.
    ///
    /// This method should only be called as part of the prepaint phase of element drawing.
    pub fn without_mouse<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.invalidator.debug_assert_prepaint();
        let first = self.next_frame.hitboxes.len();
        let result = f(self);
        for hitbox in &mut self.next_frame.hitboxes[first..] {
            hitbox.content_mask.bounds.size = Default::default();
        }
        result
    }

    /// Tab doesn't stop at anything that `f` paints.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn without_tab_stops<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let before = std::mem::replace(&mut self.has_no_tab_stops, true);
        let result = f(self);
        self.has_no_tab_stops = before;
        result
    }
}

impl Scene {
    pub(crate) fn drawn(&self) -> Option<Drawn> {
        self.drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::size;

    #[test]
    fn a_glyph_gets_an_empty_border() {
        let around = |wide: i32, high: i32| size(DevicePixels(wide), DevicePixels(high));
        let glyph = with_border(around(4, 3), vec![1, 2]);
        assert_eq!(glyph, [0, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 0]);
        let colored = with_border(around(3, 3), vec![1, 2, 3, 4]);
        assert_eq!(colored.len(), 36);
        assert_eq!(colored[16..20], [1, 2, 3, 4]);
        assert_eq!(colored.iter().filter(|&&byte| byte != 0).count(), 4);
    }
}
