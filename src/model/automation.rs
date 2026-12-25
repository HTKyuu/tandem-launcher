//! What an automation does, for which accounts and how often. All of it is what the
//! person sets, so it is saved with the settings.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// How large the inside of a window is while it is clicked, so that a spot is the
/// same one in every window.
pub const INSIDE: (u16, u16) = (800, 630);
/// In seconds.
pub const LONGEST_WAIT: u8 = 60;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Automation {
    pub id: u64,
    pub name: String,
    /// Unix time at which it was switched on, in milliseconds. None if it is off.
    pub on_since: Option<u64>,
    pub every: Every,
    #[serde(deserialize_with = "those_that_fit")]
    pub steps: Vec<Step>,
    /// User ids of its accounts.
    #[serde(deserialize_with = "those_that_fit")]
    pub users: Vec<u64>,
}

impl Automation {
    /// Whether there is something to press and somebody to press it for.
    pub fn does_something(&self) -> bool {
        let presses = |step: &Step| matches!(step, Step::Key(_) | Step::Click(Some(_)));
        self.steps.iter().any(presses) && !self.users.is_empty()
    }
}

/// In minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "f64", into = "u32")]
pub enum Every {
    One,
    Five,
    #[default]
    Ten,
}

impl From<Every> for u32 {
    fn from(every: Every) -> u32 {
        match every {
            Every::One => 1,
            Every::Five => 5,
            Every::Ten => 10,
        }
    }
}

/// The nearest one: an error would discard the automation.
impl From<f64> for Every {
    fn from(minutes: f64) -> Every {
        match minutes {
            ..3.0 => Every::One,
            3.0..7.5 => Every::Five,
            _ => Every::Ten,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Key(Key),
    /// None until the person has picked a spot. Then it does nothing.
    Click(Option<Spot>),
    /// So many seconds.
    #[serde(deserialize_with = "seconds")]
    Wait(u8),
}

/// A pixel of the inside of a window that is as large as `INSIDE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(f64, f64)", into = "(u16, u16)")]
pub struct Spot {
    pub x: u16,
    pub y: u16,
}

impl From<Spot> for (u16, u16) {
    fn from(spot: Spot) -> (u16, u16) {
        (spot.x, spot.y)
    }
}

/// Always one inside.
impl From<(f64, f64)> for Spot {
    fn from((x, y): (f64, f64)) -> Spot {
        let inside = |at: f64, size: u16| at.clamp(0., f64::from(size - 1)) as u16;
        Spot {
            x: inside(x, INSIDE.0),
            y: inside(y, INSIDE.1),
        }
    }
}

/// Only those that do nothing but play. Escape opens Roblox's menu, and the Windows
/// key and Alt lead out of the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Key {
    /// A small one from a to z.
    Letter(char),
    Digit(char),
    Left,
    Right,
    Up,
    Down,
    /// One after the other: the camera turns and turns back.
    LeftThenRight,
    Space,
    Enter,
    Tab,
    Shift,
    Ctrl,
    /// From 1 to 12.
    F(u8),
}

const NAMED: [(Key, &str); 10] = [
    (Key::Left, "left"),
    (Key::Right, "right"),
    (Key::Up, "up"),
    (Key::Down, "down"),
    (Key::LeftThenRight, "left then right"),
    (Key::Space, "space"),
    (Key::Enter, "enter"),
    (Key::Tab, "tab"),
    (Key::Shift, "shift"),
    (Key::Ctrl, "ctrl"),
];

impl Key {
    /// By the name it is saved with, in which case doesn't matter.
    pub fn named(name: &str) -> Option<Key> {
        let name = name.to_ascii_lowercase();
        if let Some((key, _)) = NAMED.iter().find(|(_, known)| *known == name) {
            return Some(*key);
        }
        let mut letters = name.chars();
        match (letters.next()?, letters.as_str()) {
            (letter @ 'a'..='z', "") => Some(Key::Letter(letter)),
            (digit @ '0'..='9', "") => Some(Key::Digit(digit)),
            ('f', number) => {
                let number = number.parse().ok()?;
                (1..=12).contains(&number).then_some(Key::F(number))
            }
            _ => None,
        }
    }
}

impl TryFrom<String> for Key {
    type Error = &'static str;

    fn try_from(name: String) -> Result<Key, Self::Error> {
        Key::named(&name).ok_or("no key that can be pressed")
    }
}

impl From<Key> for String {
    fn from(key: Key) -> String {
        match key {
            Key::Letter(one) | Key::Digit(one) => one.into(),
            Key::F(number) => format!("f{number}"),
            _ => {
                let name = NAMED.iter().find(|(named, _)| *named == key);
                name.map_or("", |(_, name)| name).to_owned()
            }
        }
    }
}

/// The automation this account is in. With several it is the one that is on the
/// longest, and none that is off.
pub fn owner(automations: &[Automation], user_id: u64) -> Option<&Automation> {
    let on = automations
        .iter()
        .filter(|automation| automation.users.contains(&user_id))
        .filter_map(|automation| Some((automation.on_since?, automation)));
    on.min_by_key(|(since, automation)| (*since, automation.id))
        .map(|(_, automation)| automation)
}

fn seconds<'de, D: Deserializer<'de>>(from: D) -> Result<u8, D::Error> {
    let seconds = f64::deserialize(from)?;
    Ok(seconds.clamp(1., f64::from(LONGEST_WAIT)).round() as u8)
}

/// Leaves out what can't be read: an error would discard the whole file, with all
/// accounts in it.
pub(super) fn those_that_fit<'de, D, T>(from: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let all = match Value::deserialize(from)? {
        Value::Array(all) => all,
        _ => Vec::new(),
    };
    let read = all.into_iter().map(serde_json::from_value);
    Ok(read.filter_map(Result::ok).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;
    use serde_json::json;

    fn on(id: u64, since: Option<u64>, users: &[u64]) -> Automation {
        Automation {
            id,
            on_since: since,
            users: users.to_vec(),
            ..Automation::default()
        }
    }

    #[test]
    fn every_key_comes_back_as_it_was_saved() {
        let letters = ('a'..='z').map(Key::Letter);
        let digits = ('0'..='9').map(Key::Digit);
        let numbered = (1..=12).map(Key::F);
        let named = NAMED.iter().map(|(key, _)| *key);
        for key in letters.chain(digits).chain(numbered).chain(named) {
            let step = Step::Key(key);
            let saved = serde_json::to_value(step).unwrap();
            assert_eq!(serde_json::from_value::<Step>(saved).unwrap(), step);
        }
        for name in ["escape", "alt", "f0", "f13", "", "ä", "ab"] {
            assert_eq!(Key::named(name), None, "{name}");
        }
    }

    #[test]
    fn what_cant_be_read_costs_only_itself() {
        let saved = json!({
            "rejoin": true,
            "stayActive": [1, 2],
            "automations": [
                {
                    "id": 1,
                    "name": "Claim",
                    "onSince": 5,
                    "every": 4,
                    "steps": [
                        {"key": "left then right"}, {"key": "escape"}, {"jump": 1},
                        {"wait": 0}, {"wait": 200}, {"click": null},
                        {"click": [332, 279]}, {"click": [-4, 9000]}
                    ],
                    "users": [7, "x", 8]
                },
                "broken",
                {"id": "broken"},
                {}
            ]
        });
        let settings: Settings = serde_json::from_value(saved).unwrap();
        assert!(settings.rejoin);
        let spot = |x, y| Step::Click(Some(Spot { x, y }));
        let claim = Automation {
            id: 1,
            name: "Claim".into(),
            on_since: Some(5),
            every: Every::Five,
            steps: vec![
                Step::Key(Key::LeftThenRight),
                Step::Wait(1),
                Step::Wait(60),
                Step::Click(None),
                spot(332, 279),
                spot(0, 629),
            ],
            users: vec![7, 8],
        };
        assert_eq!(settings.automations, [claim, Automation::default()]);
        let again = serde_json::to_value(&settings).unwrap();
        assert_eq!(serde_json::from_value::<Settings>(again).unwrap(), settings);
    }

    #[test]
    fn no_list_at_all_is_an_empty_one() {
        let settings = serde_json::from_value::<Settings>(json!({"automations": 3}));
        assert_eq!(settings.unwrap(), Settings::default());
    }

    #[test]
    fn an_account_belongs_to_the_one_that_is_on_the_longest() {
        let all = [
            on(1, None, &[7, 8, 9]),
            on(2, Some(200), &[7, 8]),
            on(3, Some(100), &[7]),
        ];
        let owner = |user_id| owner(&all, user_id).map(|automation| automation.id);
        assert_eq!([owner(7), owner(8), owner(9)], [Some(3), Some(2), None]);
    }
}
