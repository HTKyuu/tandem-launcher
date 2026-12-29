//! What to start: the place a person typed in, and the `roblox-player` link
//! that starts Roblox there.

use url::Url;

use crate::model::Secret;

/// Where Roblox should go. Without a place it just opens.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Target {
    pub place_id: Option<u64>,
    /// One server of the place, as read from a log file.
    pub game_id: Option<String>,
    /// A private server of the place. It goes before `game_id`.
    pub link_code: Option<Secret>,
    /// It starts hidden, so it should need little of the computer.
    pub light: bool,
}

/// Where a person wants accounts to go. Without a place Roblox just opens.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Goal {
    pub place_id: Option<u64>,
    /// Of a private server.
    pub link_code: Option<Secret>,
}

impl From<Option<u64>> for Goal {
    fn from(place_id: Option<u64>) -> Goal {
        Goal {
            place_id,
            link_code: None,
        }
    }
}

/// What a link to a private server tells.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerLink {
    Known {
        place_id: u64,
        link_code: Secret,
    },
    /// Only Roblox knows where this code leads.
    Shared(Secret),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceError {
    PrivateServer,
    NotAPlace,
}

/// Roblox's ids are far smaller. Other programs, also Roblox's own page, only have
/// numbers up to here exactly.
const LARGEST_PLACE_ID: u64 = (1 << 53) - 1;

/// The place id in what a person typed: nothing, the id itself or a link to the
/// game's page.
pub fn parse_place(text: &str) -> Result<Option<u64>, PlaceError> {
    let text = text.trim();
    if text.is_empty() {
        Ok(None)
    } else if text.bytes().all(|b| b.is_ascii_digit()) {
        place_id(text).map(Some)
    } else {
        place_in_link(text).map(Some)
    }
}

pub(crate) fn place_id(digits: &str) -> Result<u64, PlaceError> {
    // `parse` alone would also take a plus sign.
    digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|id| (1..=LARGEST_PLACE_ID).contains(id))
        .ok_or(PlaceError::NotAPlace)
}

fn place_in_link(text: &str) -> Result<u64, PlaceError> {
    let link = roblox_link(text).ok_or(PlaceError::NotAPlace)?;
    if shares_a_server(&link) || value_of(&link, LINK_CODE).is_some() {
        return Err(PlaceError::PrivateServer);
    }
    place_of(&link)
}

const LINK_CODE: &str = "privateServerLinkCode";

/// The private server in what a person typed. None if it is something else.
pub fn parse_server(text: &str) -> Option<ServerLink> {
    let link = roblox_link(text.trim())?;
    let code = |key| {
        let code = value_of(&link, key).filter(|code| is_code(code));
        code.map(Secret::new)
    };
    if shares_a_server(&link) {
        return code("code").map(ServerLink::Shared);
    }
    Some(ServerLink::Known {
        place_id: place_of(&link).ok()?,
        link_code: code(LINK_CODE)?,
    })
}

/// Roblox's codes are far shorter.
pub(crate) fn is_code(code: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (1..=200).contains(&code.len()) && code.bytes().all(fits)
}

fn roblox_link(text: &str) -> Option<Url> {
    let lower = text.to_ascii_lowercase();
    let link = if lower.starts_with("https://") || lower.starts_with("http://") {
        Url::parse(text)
    } else {
        Url::parse(&format!("https://{text}"))
    };
    link.ok().filter(is_roblox)
}

fn path_of(link: &Url) -> Vec<&str> {
    let mut path: Vec<&str> = link.path_segments().into_iter().flatten().collect();
    if path.first().is_some_and(|first| is_language(first)) {
        path.remove(0);
    }
    path
}

/// What the link says for this key, if that isn't empty.
fn value_of(link: &Url, key: &str) -> Option<String> {
    let mut pairs = link.query_pairs();
    let value = pairs.find(|(name, value)| name == key && !value.is_empty());
    value.map(|(_, value)| value.into_owned())
}

fn shares_a_server(link: &Url) -> bool {
    let is_shared = matches!(
        path_of(link)[..],
        ["share" | "share-links"] | ["share" | "share-links", ""]
    );
    is_shared && value_of(link, "type").is_some_and(|kind| kind.eq_ignore_ascii_case("server"))
}

fn place_of(link: &Url) -> Result<u64, PlaceError> {
    match path_of(link)[..] {
        ["games", id, ..] => place_id(id),
        _ => Err(PlaceError::NotAPlace),
    }
}

fn is_roblox(link: &Url) -> bool {
    link.port().is_none()
        && link.username().is_empty()
        && link.password().is_none()
        && link
            .host_str()
            .is_some_and(|host| host == "roblox.com" || host.ends_with(".roblox.com"))
}

/// A part like `de` or `pt-br`.
fn is_language(part: &str) -> bool {
    part.split('-')
        .all(|half| half.len() == 2 && half.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// The link that starts Roblox with a ticket. It is a secret like the ticket.
pub fn launch_link(ticket: &Secret, target: &Target, tracker: u64, now_ms: u64) -> Secret {
    let ticket = ticket.expose();
    let (mode, place_launcher) = match target.place_id {
        None => ("app", String::new()),
        Some(place_id) => {
            let address = place_launcher(place_id, target, tracker);
            ("play", format!("+placelauncherurl:{}", encode(&address)))
        }
    };
    Secret::new(format!(
        "roblox-player:1+launchmode:{mode}+gameinfo:{ticket}+launchtime:{now_ms}\
         {place_launcher}+browsertrackerid:{tracker}\
         +robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp"
    ))
}

/// The address Roblox asks for the server to join.
fn place_launcher(place_id: u64, target: &Target, tracker: u64) -> String {
    let game_id = target.game_id.as_deref().filter(|id| is_game_id(id));
    let (request, game) = match (&target.link_code, game_id) {
        (Some(code), _) => {
            let code = encode(code.expose());
            ("RequestPrivateGame", format!("&linkCode={code}"))
        }
        (None, None) => ("RequestGame", String::new()),
        (None, Some(id)) => ("RequestGameJob", format!("&gameId={id}")),
    };
    format!(
        "https://assetgame.roblox.com/game/PlaceLauncher.ashx?request={request}\
         &browserTrackerId={tracker}&placeId={place_id}{game}&isPlayTogetherGame=false"
    )
}

/// Whether it is 8-4-4-4-12 hex digits. It comes from a log file, so nothing
/// else may get into a link.
pub(crate) fn is_game_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, b)| match index {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Percent-encodes all but letters, digits, `-`, `_` and `.`, so that nothing
/// in it can be taken for a part of the link around it.
pub(crate) fn encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME_ID: &str = "0a1b2c3d-4e5f-6789-ABCD-ef0123456789";

    fn link(place_id: Option<u64>, game_id: Option<&str>) -> String {
        let target = Target {
            place_id,
            game_id: game_id.map(str::to_string),
            ..Target::default()
        };
        launch_link(&Secret::new("T"), &target, 7, 9)
            .expose()
            .to_string()
    }

    /// The link into a game, with its already encoded PlaceLauncher address.
    fn play(place_launcher: &str) -> String {
        format!(
            "roblox-player:1+launchmode:play+gameinfo:T+launchtime:9\
             +placelauncherurl:{place_launcher}+browsertrackerid:7\
             +robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp"
        )
    }

    #[test]
    fn a_private_server_is_known_or_shared() {
        let known = |place_id, code| {
            let link_code = Secret::new(code);
            Some(ServerLink::Known {
                place_id,
                link_code,
            })
        };
        let shared = |code| Some(ServerLink::Shared(Secret::new(code)));
        for (text, expected) in [
            (
                " https://www.roblox.com/games/1818/x?privateServerLinkCode=0912 ",
                known(1818, "0912"),
            ),
            (
                "roblox.com/de/games/1818?a=b&privateServerLinkCode=a-B_9",
                known(1818, "a-B_9"),
            ),
            (
                "https://www.roblox.com/share?code=0a1b&type=Server",
                shared("0a1b"),
            ),
            (
                "roblox.com/share-links?type=server&code=0a1b",
                shared("0a1b"),
            ),
            ("https://www.roblox.com/share?code=0a1b&type=Profile", None),
            ("https://www.roblox.com/share?type=Server", None),
            ("https://www.roblox.com/games/1818", None),
            (
                "https://www.roblox.com/games/x?privateServerLinkCode=1",
                None,
            ),
            ("roblox.com/games/1818?privateServerLinkCode=1%262", None),
            ("https://evil.example/games/1?privateServerLinkCode=9", None),
            ("https://evil.example/share?code=1&type=Server", None),
            ("1818", None),
            ("", None),
        ] {
            assert_eq!(parse_server(text), expected, "{text}");
        }
    }

    #[test]
    fn a_private_server_has_a_link_of_its_own() {
        let target = |code: &str| Target {
            place_id: Some(1818),
            // The code counts.
            game_id: Some(GAME_ID.into()),
            link_code: Some(Secret::new(code)),
            light: false,
        };
        let link = |code| launch_link(&Secret::new("T"), &target(code), 7, 9);
        let address = "https%3A%2F%2Fassetgame.roblox.com%2Fgame%2FPlaceLauncher.ashx\
             %3Frequest%3DRequestPrivateGame%26browserTrackerId%3D7%26placeId%3D1818\
             %26linkCode%3D0912%26isPlayTogetherGame%3Dfalse";
        assert_eq!(link("0912").expose(), play(address));
        // Nothing in the code can be taken for something else.
        assert!(
            link("1&a=b+c")
                .expose()
                .contains("linkCode%3D1%2526a%253Db%252Bc%26")
        );
        assert!(!format!("{:?}", target("0912")).contains("0912"));
    }

    #[test]
    fn a_place_is_nothing_an_id_or_a_game_link() {
        assert_eq!(parse_place(""), Ok(None));
        assert_eq!(parse_place("   "), Ok(None));
        assert_eq!(parse_place("  4820173365 "), Ok(Some(4820173365)));
        // The largest one.
        let largest = 9007199254740991;
        assert_eq!(parse_place("9007199254740991"), Ok(Some(largest)));
        for (link, id) in [
            ("https://www.roblox.com/games/1818/Crossroads", 1818),
            ("https://www.roblox.com/de/games/1818", 1818),
            ("https://www.roblox.com/pt-br/games/1818/x", 1818),
            ("  https://www.roblox.com/games/1818/x?a=b#c  ", 1818),
            ("http://www.roblox.com/games/1818", 1818),
            ("www.roblox.com/games/1818/x", 1818),
            ("roblox.com/games/1818", 1818),
            ("HTTPS://WWW.ROBLOX.COM/games/1818", 1818),
            ("https://web.roblox.com:443/games/1818/", 1818),
            (
                "https://www.roblox.com/games/1818?privateServerLinkCode=",
                1818,
            ),
        ] {
            assert_eq!(parse_place(link), Ok(Some(id)), "{link}");
        }
    }

    #[test]
    fn private_server_links_are_told_apart() {
        for link in [
            "https://www.roblox.com/games/1818/x?privateServerLinkCode=9",
            "roblox.com/games/1818?a=b&privateServerLinkCode=9",
            "https://www.roblox.com/share?code=abc&type=Server",
            "https://www.roblox.com/share?type=server&code=abc",
            "www.roblox.com/share/?code=abc&type=SERVER",
        ] {
            assert_eq!(parse_place(link), Err(PlaceError::PrivateServer), "{link}");
        }
    }

    #[test]
    fn anything_else_is_not_a_place() {
        for bad in [
            "hello",
            "0",
            "-5",
            "+5",
            "12 34",
            "99999999999999999999999",
            "18446744073709551615",
            "18446744073709551616",
            "9007199254740992",
            "https://www.roblox.com/games/9007199254740992",
            "https://evil.example/games/1818",
            "https://evilroblox.com/games/1818",
            "https://roblox.com.evil.example/games/1818",
            "https://www.roblox.com@evil.example/games/1818",
            "https://user@www.roblox.com/games/1818",
            "https://:pw@www.roblox.com/games/1818",
            "https://www.roblox.com:8443/games/1818",
            "ftp://www.roblox.com/games/1818",
            "roblox-player:1",
            "https://www.roblox.com/",
            "https://www.roblox.com/games/",
            "https://www.roblox.com/games/0",
            "https://www.roblox.com/games/+5",
            "https://www.roblox.com/games/abc",
            "https://www.roblox.com/users/1818",
            "https://www.roblox.com/users/games/1818",
            "https://www.roblox.com/share?code=abc&type=ExperienceInvite",
            "https://evil.example/share?code=abc&type=Server",
            "https://evil.example/games/1?privateServerLinkCode=9",
        ] {
            assert_eq!(parse_place(bad), Err(PlaceError::NotAPlace), "{bad}");
        }
    }

    #[test]
    fn a_place_starts_the_game() {
        let expected = play(
            "https%3A%2F%2Fassetgame.roblox.com%2Fgame%2FPlaceLauncher.ashx%3F\
             request%3DRequestGame%26browserTrackerId%3D7%26placeId%3D1818%26\
             isPlayTogetherGame%3Dfalse",
        );

        assert_eq!(link(Some(1818), None), expected);
    }

    #[test]
    fn a_game_id_joins_that_server() {
        let expected = play(&format!(
            "https%3A%2F%2Fassetgame.roblox.com%2Fgame%2FPlaceLauncher.ashx%3F\
             request%3DRequestGameJob%26browserTrackerId%3D7%26placeId%3D1818%26\
             gameId%3D{GAME_ID}%26isPlayTogetherGame%3Dfalse"
        ));

        assert_eq!(link(Some(1818), Some(GAME_ID)), expected);
    }

    #[test]
    fn without_a_place_only_the_app_opens() {
        let expected = "roblox-player:1+launchmode:app+gameinfo:T+launchtime:9\
                        +browsertrackerid:7+robloxLocale:en_us+gameLocale:en_us\
                        +channel:+LaunchExp:InApp";

        assert_eq!(link(None, None), expected);
        assert_eq!(link(None, Some(GAME_ID)), expected);
    }

    #[test]
    fn an_invalid_game_id_is_left_out() {
        let without = link(Some(1818), None);
        for bad in [
            "",
            "abc",
            "0a1b2c3d-4e5f-6789-abcd-ef012345678",
            "0a1b2c3d-4e5f-6789-abcd-ef01234567890",
            "0a1b2c3d4-e5f-6789-abcd-ef0123456789",
            "0a1b2c3d-4e5f-6789-abcd-ef012345678g",
            "0a1b2c3d-4e5f-6789-abcd-ef012345678+",
            "0a1b2c3d-4e5f-6789-abcd-ef01234567é",
            "------------------------------------",
        ] {
            assert_eq!(link(Some(1818), Some(bad)), without, "{bad}");
        }
    }
}
