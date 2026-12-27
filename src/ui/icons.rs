//! The icons. They are drawn like assets/logo/tandem-line.svg: 24 x 24, lines
//! of 1.8. Each takes the color of the text around it.

use std::collections::HashMap;
use std::sync::LazyLock;

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels,
    Radians, SharedString, Style, TransformationMatrix, Window, px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    /// The same line as in that file.
    Logo,
    Home,
    Games,
    Settings,
    Friends,
    Shirt,
    /// A bolt.
    Automation,
    Performance,
    Person,
    Plus,
    Copy,
    Check,
    X,
    Minimize,
    Maximize,
    Restore,
    Up,
    Down,
    Details,
    Logs,
    Show,
    Hide,
    Rejoin,
    /// A door with an arrow out of it.
    SignOut,
    Restart,
    Dots,
    Play,
    Warning,
    /// Three quarters of a circle.
    Ring,
    /// One of a keyboard.
    Key,
    /// A pointer that clicks.
    Click,
    Clock,
    Bin,
    Back,
    Forward,
    /// Six dots, where something can be taken.
    Grip,
}

impl Icon {
    fn path(self) -> String {
        let line = match self {
            Icon::Logo => "M3.5 5.5H8a2 2 0 0 1 2 2V19M20.5 5.5H16a2 2 0 0 0-2 2V19",
            Icon::Warning => "M12 4.5 21 19.5H3zM12 10v4.5M12 17v.01",
            Icon::Home => "M4 11 12 4l8 7v9h-5v-6H9v6H4z",
            Icon::Games => {
                return [(4, 4), (13, 4), (4, 13), (13, 13)]
                    .map(|(x, y)| square(x, y))
                    .concat();
            }
            Icon::Settings => {
                let lines = "M4 7h9M17 7h3M4 17h3M11 17h9";
                return lines.to_owned() + &circle(15., 7., 2.) + &circle(9., 17., 2.);
            }
            Icon::Friends => {
                let lines =
                    "M2.8 19q0-5 6.2-5t6.2 5M15.8 5.4a3.3 3.3 0 0 1 0 6.2M17.6 14.4q3.6.9 3.6 4.6";
                return circle(9., 8.5, 3.3) + lines;
            }
            Icon::Shirt => {
                "M8.5 4 3.3 6.9l1.9 4L7.5 9.9V20h9V9.9l2.3 1 1.9-4L15.5 4a3.5 3.5 0 0 1-7 0z"
            }
            Icon::Automation => "M13 3.5 5.5 13.5H11L10.5 20.5 18.5 10.5H12.8z",
            Icon::Performance => "M3 12.5h4l3-7.5 4 14 3-6.5h4",
            Icon::Person => return circle(12., 8.5, 3.5) + "M5 20q0-5 7-5t7 5",
            Icon::Plus => "M12 5v14M5 12h14",
            Icon::Copy => {
                "M11 9h7a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2zM15 9V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h3"
            }
            Icon::Check => "m5 12.5 4.5 4.5L19 7.5",
            Icon::X => "M7 7l10 10M17 7 7 17",
            Icon::Minimize => "M6 12h12",
            Icon::Maximize => {
                "M8 6h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z"
            }
            Icon::Restore => {
                "M7 9h6a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2zM9.5 5H17a2 2 0 0 1 2 2v7.5"
            }
            Icon::Up => "m6 15 6-6 6 6",
            Icon::Down => "m6 9 6 6 6-6",
            Icon::Details => "M4 19v-8M10 19V5M16 19v-6M3 19h18",
            Icon::Logs => "M4 6h16M4 10.5h10M4 15h16M4 19.5h7",
            Icon::Show => {
                let lines = "M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z";
                return lines.to_owned() + &circle(12., 12., 2.8);
            }
            Icon::Hide => {
                "M4 4l16 16M9.5 5.9A9 9 0 0 1 12 5.5c6 0 9.5 6.5 9.5 6.5a17 17 0 0 1-3 3.7M6 7.8A16 16 0 0 0 2.5 12S6 18.5 12 18.5a9 9 0 0 0 3.8-.8"
            }
            Icon::Rejoin => "M14 4h5v16h-5M4 12h11M11 8l4 4-4 4",
            Icon::SignOut => "M10 4H5v16h5M9 12h11M16 8l4 4-4 4",
            Icon::Restart => "M20 12a8 8 0 1 1-2.5-5.8M20 4v4.5h-4.5",
            Icon::Dots => {
                return [5., 12., 19.].map(|x| circle(x, 12., 1.9)).concat();
            }
            Icon::Play => "M7 4.6v14.8L19.4 12z",
            Icon::Ring => "M12 4a8 8 0 1 1-8 8",
            Icon::Key => {
                "M6.5 4.5h11a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2v-11a2 2 0 0 1 2-2zM9 15.5h6"
            }
            Icon::Click => {
                "M10 10l10 4-4.4 1.8L14 20zM8.5 4v2.5M4 8.5h2.5M5.2 5.2 7 7M12 5.4l-1 1.6M5.4 12 7 11"
            }
            Icon::Clock => return circle(12., 12., 8.) + "M12 7.5V12l3 2",
            Icon::Bin => {
                "M4.5 7h15M9.5 7V4.5h5V7M6.5 7l.8 12.5h9.4L17.5 7M10.3 10.5v5.5M13.7 10.5v5.5"
            }
            Icon::Back => "m14.5 6-6 6 6 6",
            Icon::Forward => "m9.5 6 6 6-6 6",
            Icon::Grip => {
                let dots = [
                    (9., 6.),
                    (15., 6.),
                    (9., 12.),
                    (15., 12.),
                    (9., 18.),
                    (15., 18.),
                ];
                return dots.map(|(x, y)| circle(x, y, 1.4)).concat();
            }
        };
        line.to_owned()
    }

    /// The whole file.
    fn svg(self) -> String {
        let look = match self {
            Icon::Dots | Icon::Play | Icon::Grip => r#"fill="black""#,
            Icon::Ring => r#"fill="none" stroke="black" stroke-width="2.4""#,
            _ => r#"fill="none" stroke="black" stroke-width="1.8""#,
        };
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" {look} stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"#,
            self.path()
        )
    }
}

/// 7 wide, with round corners.
fn square(x: i32, y: i32) -> String {
    let x = f64::from(x) + 1.5;
    let corner = |to: &str| format!("a1.5 1.5 0 0 1 {to}");
    let [a, b, c, d] = ["1.5 1.5", "-1.5 1.5", "-1.5 -1.5", "1.5 -1.5"].map(corner);
    format!("M{x} {y}h4{a}v4{b}h-4{c}v-4{d}z")
}

fn circle(x: f64, y: f64, r: f64) -> String {
    let (left, wide) = (x - r, 2. * r);
    format!("M{left} {y}a{r} {r} 0 1 0 {wide} 0a{r} {r} 0 1 0 -{wide} 0")
}

/// An icon on the page. It is only decoration: the button needs a text or a name.
pub struct Drawn {
    icon: Icon,
    size: f32,
    color: Option<Hsla>,
    opacity: f32,
    /// In full turns.
    turn: f32,
    scale: f32,
}

pub fn icon(icon: Icon) -> Drawn {
    Drawn {
        icon,
        size: 15.,
        color: None,
        opacity: 1.,
        turn: 0.,
        scale: 1.,
    }
}

impl Drawn {
    pub fn size(self, size: f32) -> Drawn {
        Drawn { size, ..self }
    }

    pub fn color(self, color: Hsla) -> Drawn {
        let color = Some(color);
        Drawn { color, ..self }
    }

    pub fn opacity(self, opacity: f32) -> Drawn {
        Drawn { opacity, ..self }
    }

    pub fn turn(self, turn: f32) -> Drawn {
        Drawn { turn, ..self }
    }

    pub fn scale(self, scale: f32) -> Drawn {
        Drawn { scale, ..self }
    }
}

impl Element for Drawn {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = px(self.size).into();
        style.size.height = px(self.size).into();
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        static FILES: LazyLock<files::Files> = LazyLock::new(files::Files::default);
        if self.opacity <= 0. {
            return;
        }
        let color = self.color.unwrap_or_else(|| window.text_style().color);
        let (name, file) = FILES.get(self.icon);
        let mut change = TransformationMatrix::unit();
        if self.turn != 0. || self.scale != 1. {
            let center = bounds.center().scale(window.scale_factor());
            change = change
                .translate(center)
                .rotate(Radians(self.turn * std::f32::consts::TAU))
                .scale(gpui::size(self.scale, self.scale))
                .translate(gpui::point(-center.x, -center.y));
        }
        let color = color.opacity(self.opacity);
        // It can only fail if the icon can't be read, which a test makes sure of.
        let _ = window.paint_svg(bounds, name, Some(file.as_bytes()), change, color, cx);
    }
}

/// Every file is written only once.
mod files {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    pub struct Files(Mutex<HashMap<Icon, (SharedString, SharedString)>>);

    impl Files {
        pub fn get(&self, icon: Icon) -> (SharedString, SharedString) {
            let mut files = self
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let new = || (format!("{icon:?}").into(), icon.svg().into());
            files.entry(icon).or_insert_with(new).clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squares_and_circles_are_closed_lines() {
        assert_eq!(circle(5., 7., 2.), "M3 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0");
        assert!(square(4, 4).starts_with("M5.5 4h4") && square(4, 4).ends_with('z'));
    }
}
