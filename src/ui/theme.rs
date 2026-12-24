//! The colors. There are four sets, and every transparency makes its own out of
//! them.

use gpui::{BoxShadow, Global, Hsla, Rgba, point, px, rgb, rgba};

use crate::model::{Style, Theme};

/// Everything is drawn with these. They are named after what they are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    /// The ground of the window.
    pub glass: Hsla,
    pub fg: Hsla,
    /// Quiet text.
    pub mute: Hsla,
    pub line: Hsla,
    pub edge: Hsla,
    /// The frame and the shine of the field with the focus.
    pub lit: Hsla,
    pub shine: Hsla,
    /// A quiet area.
    pub soft: Hsla,
    /// What is chosen.
    pub sel: Hsla,
    /// Under the pointer.
    pub hover: Hsla,
    /// The main button, and under the pointer.
    pub act: Hsla,
    pub acth: Hsla,
    /// The main button when it can't be used.
    pub off: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    /// What lies above the page.
    pub over: Hsla,
    /// The same, a little see-through.
    pub float: Hsla,
    /// The ground of pictures, which is always solid.
    pub picture: Hsla,
    /// The same on something chosen.
    pub picture_on: Hsla,
    /// What everything glows in, so that it can be read over any desktop.
    pub halo: Hsla,
    /// How much of the ground is gone, from 0 to 1.
    pub clear: f32,
}

/// The colors now: of the page, and of all that stays solid above it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub page: Colors,
    pub solid: Colors,
    pub light: bool,
}

impl Global for Look {}

struct Set {
    bg: u32,
    fg: u32,
    mute: u32,
    line: u32,
    edge: u32,
    soft: u32,
    sel: u32,
    hover: u32,
    act: u32,
    acth: u32,
    over: u32,
    warn: u32,
    bad: u32,
}

const GRAPHITE: Set = Set {
    bg: 0x141414,
    fg: 0xf2f2f2,
    mute: 0xa8a8a8,
    line: 0x2a2a2a,
    edge: 0x464646,
    soft: 0x1e1e1e,
    sel: 0x363636,
    hover: 0x282828,
    act: 0x464646,
    acth: 0x525252,
    over: 0x262626,
    warn: 0xf2c94c,
    bad: 0xff8a80,
};
const BLACK: Set = Set {
    bg: 0x000000,
    fg: 0xffffff,
    mute: 0xa3a3a3,
    line: 0x262626,
    edge: 0x404040,
    soft: 0x141414,
    sel: 0x303030,
    hover: 0x1c1c1c,
    act: 0x3d3d3d,
    acth: 0x4b4b4b,
    over: 0x1a1a1a,
    warn: 0xf2c94c,
    bad: 0xff8a80,
};
const WHITE: Set = Set {
    bg: 0xffffff,
    fg: 0x000000,
    mute: 0x616161,
    line: 0xe4e4e4,
    edge: 0xbdbdbd,
    soft: 0xf5f5f5,
    sel: 0xdcdcdc,
    hover: 0xededed,
    act: 0xc9c9c9,
    acth: 0xbababa,
    over: 0xffffff,
    warn: 0x7a5b00,
    bad: 0xb3261e,
};
const SILVER: Set = Set {
    bg: 0xdcdcdc,
    fg: 0x141414,
    mute: 0x474747,
    line: 0xc4c4c4,
    edge: 0x9e9e9e,
    soft: 0xd0d0d0,
    sel: 0xbcbcbc,
    hover: 0xc7c7c7,
    act: 0xa9a9a9,
    acth: 0x9b9b9b,
    over: 0xe4e4e4,
    warn: 0x6b4f00,
    bad: 0x8c1d18,
};

/// So much of `color`, and the rest of `other`.
pub fn mix(color: Rgba, share: f32, other: Rgba) -> Rgba {
    let share = share.clamp(0., 1.);
    let a = color.a * share + other.a * (1. - share);
    if a == 0. {
        return rgba(0);
    }
    let part = |one: f32, two: f32| (one * color.a * share + two * other.a * (1. - share)) / a;
    Rgba {
        r: part(color.r, other.r),
        g: part(color.g, other.g),
        b: part(color.b, other.b),
        a,
    }
}

fn thin(color: Rgba, share: f32) -> Rgba {
    Rgba {
        a: color.a * share.clamp(0., 1.),
        ..color
    }
}

impl Look {
    /// `transparency` is in percent.
    pub fn new(theme: Theme, style: Style, system_is_light: bool, transparency: u8) -> Look {
        let light = match theme {
            Theme::System => system_is_light,
            Theme::Dark => false,
            Theme::Light => true,
        };
        let set = match (light, style) {
            (false, Style::Tone) => GRAPHITE,
            (false, Style::Plain) => BLACK,
            (true, Style::Plain) => WHITE,
            (true, Style::Tone) => SILVER,
        };
        let solid = Colors::solid(&set);
        let clear = f32::from(transparency.min(100)) / 100.;
        let page = if clear == 0. {
            solid
        } else {
            Colors::glass(&set, solid, clear)
        };
        Look { page, solid, light }
    }
}

impl Colors {
    fn solid(set: &Set) -> Colors {
        let fg = rgb(set.fg);
        Colors {
            glass: rgb(set.bg).into(),
            fg: fg.into(),
            mute: rgb(set.mute).into(),
            line: rgb(set.line).into(),
            edge: rgb(set.edge).into(),
            lit: thin(fg, 0.34).into(),
            shine: thin(fg, 0.09).into(),
            soft: rgb(set.soft).into(),
            sel: rgb(set.sel).into(),
            hover: rgb(set.hover).into(),
            act: rgb(set.act).into(),
            acth: rgb(set.acth).into(),
            off: rgb(set.hover).into(),
            warn: rgb(set.warn).into(),
            bad: rgb(set.bad).into(),
            over: rgb(set.over).into(),
            float: thin(rgb(set.over), 0.97).into(),
            picture: rgb(set.sel).into(),
            picture_on: rgb(set.act).into(),
            halo: rgba(0).into(),
            clear: 0.,
        }
    }

    /// Every area gets thinner until only text and lines are left. Lines turn to a
    /// gray that can be seen on black and on white, and quiet text gets as strong
    /// as the rest.
    fn glass(set: &Set, solid: Colors, clear: f32) -> Colors {
        let left = 1. - clear;
        // Halfway the glass itself can be such a gray, so the lines wait.
        let late = clear * clear * clear;
        let fg = rgb(set.fg);
        // Something is always left under the pointer.
        let under_pointer = rgba(0x80808040);
        Colors {
            glass: thin(rgb(set.bg), left).into(),
            mute: mix(fg, clear * 2., rgb(set.mute)).into(),
            line: mix(rgba(0x808080a0), late, rgb(set.line)).into(),
            edge: mix(rgb(0x808080), late, rgb(set.edge)).into(),
            lit: mix(rgb(0x808080), late, thin(fg, 0.34)).into(),
            shine: mix(rgba(0x80808060), late, thin(fg, 0.09)).into(),
            soft: thin(rgb(set.soft), left).into(),
            sel: thin(rgb(set.sel), left).into(),
            act: thin(rgb(set.act), left).into(),
            off: thin(rgb(set.hover), left).into(),
            hover: mix(rgb(set.hover), left, under_pointer).into(),
            acth: mix(rgb(set.acth), left, under_pointer).into(),
            halo: thin(rgb(set.bg), clear).into(),
            clear,
            ..solid
        }
    }

    /// The glow for all text and icons, if there is one.
    pub fn glow(&self) -> Option<Hsla> {
        (self.clear > 0.).then_some(self.halo)
    }

    /// The line areas have when they are see-through.
    pub fn rim(&self) -> Vec<BoxShadow> {
        if self.clear == 0. {
            return Vec::new();
        }
        vec![inside(self.line.opacity(self.clear))]
    }

    /// The same around something chosen.
    pub fn rim_on(&self) -> Vec<BoxShadow> {
        if self.clear == 0. {
            return Vec::new();
        }
        vec![inside(self.fg.opacity(self.clear * 0.8)), self.line_glow()]
    }

    /// For thin things like the slider.
    pub fn thin_glow(&self) -> Vec<BoxShadow> {
        if self.clear == 0. {
            return Vec::new();
        }
        vec![self.line_glow()]
    }

    fn line_glow(&self) -> BoxShadow {
        BoxShadow {
            color: self.halo,
            offset: point(px(0.), px(0.)),
            blur_radius: px(4.),
            spread_radius: px(0.),
            inset: false,
        }
    }
}

pub fn inside(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: true,
    }
}

/// The shadow of what lies above the page.
pub fn shadow(down: f32, blur: f32, strength: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: gpui::black().opacity(strength),
        offset: point(px(0.), px(down)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(theme: Theme, system_is_light: bool, transparency: u8) -> Look {
        Look::new(theme, Style::Tone, system_is_light, transparency)
    }

    #[test]
    fn system_follows_windows_and_the_others_dont() {
        assert!(look(Theme::System, true, 0).light);
        assert!(!look(Theme::System, false, 0).light);
        assert!(!look(Theme::Dark, true, 0).light);
        assert!(look(Theme::Light, false, 0).light);
    }

    #[test]
    fn without_transparency_nothing_is_see_through() {
        let look = look(Theme::Dark, false, 0);
        assert_eq!(look.page, look.solid);
        assert_eq!(look.page.glass.a, 1.);
        assert!(look.page.glow().is_none() && look.page.rim().is_empty());
    }

    #[test]
    fn at_full_transparency_only_text_and_lines_are_left() {
        let look = look(Theme::Dark, false, 100);
        for area in [
            look.page.glass,
            look.page.soft,
            look.page.sel,
            look.page.act,
        ] {
            assert_eq!(area.a, 0.);
        }
        assert_eq!(look.page.fg.a, 1.);
        assert!(look.page.line.a > 0.5 && look.page.hover.a > 0.2);
        // What lies above stays as it is.
        assert_eq!(look.solid.over.a, 1.);
    }

    #[test]
    fn colors_are_mixed_by_what_can_be_seen_of_them() {
        assert_eq!(mix(rgb(0xffffff), 0.5, rgba(0)).r, 1.);
        assert_eq!(mix(rgb(0xffffff), 0.5, rgba(0)).a, 0.5);
        assert_eq!(mix(rgb(0xffffff), 2., rgb(0)), rgb(0xffffff));
        assert_eq!(mix(rgb(0xffffff), 0.5, rgb(0)).g, 0.5);
    }
}
