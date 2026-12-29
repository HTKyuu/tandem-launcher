//! The short sentences the person reads.

use std::borrow::Cow;

use crate::avatars::AvatarNotice;
use crate::friends::FriendNotice;
use crate::link::PlaceError;
use crate::login::LoginError;
use crate::model::Saved;
use crate::platform::{NO_ROBLOX, NO_WEB_VIEW};
use crate::sessions::{Notice, PlayError};
use crate::web::{AccountError, WebError};

pub const NOT_A_PLACE: &str = "That's not a place ID or game link.";
pub const NOT_A_SERVER: &str = "That's not a private server link.";
pub const OTHER_GAME: &str = "This private server belongs to another game.";
pub const NEEDS_ACCOUNT: &str = "This link needs an account that is logged in.";
pub const DEAD_LINK: &str = "Roblox doesn't accept this private server link.";
pub const SERVER_GONE: &str = "This private server isn't saved any more.";
const NO_CONNECTION: &str = "No internet connection.";
pub const NOTHING_FREE: &str = "These items aren't free any more.";
const ROBLOX_FAILED: &str = "Something went wrong at Roblox. Try again later.";
pub const NOT_SAVED: &str = "Couldn't save your changes.";
pub(crate) use crate::platform::LOGINS_LOCKED;
pub const CLOSE_ROBLOX_FIRST: &str = "Close Roblox first, then start your accounts here.";

/// How the notices call an account.
pub fn name_of(saved: &Saved, user_id: u64) -> Cow<'_, str> {
    let account = saved.accounts.iter().find(|a| a.user_id == user_id);
    let name = account.map(|account| account.display_name.as_str());
    match name {
        Some(name) if saved.settings.streamer_mode => Cow::Owned(first_letter(name)),
        name => Cow::Borrowed(name.unwrap_or("This account")),
    }
}

/// What streamer mode makes of a name.
pub fn first_letter(name: &str) -> String {
    let first = name.chars().next();
    first.map_or(String::new(), |first| format!("{first}..."))
}

pub fn close_first(name: &str) -> String {
    format!("Close {name} first.")
}

pub fn could_not_join(name: &str) -> String {
    format!("{name} couldn't join the game.")
}

/// Without a log it may really be in the game.
pub fn not_joined_yet(name: &str, hidden: bool) -> String {
    let how = if hidden {
        "Use Show window in its menu to check it."
    } else {
        "Check its Roblox window."
    };
    format!("{name} hasn't joined yet. {how}")
}

pub fn login_not_saved(name: &str) -> String {
    format!("Couldn't save the new login of {name}. You may have to log in again.")
}

/// `name` is that of the account the notice is about, if it is about one.
pub fn of_play(notice: Notice, name: &str) -> String {
    match notice {
        Notice::AlreadyRunning(_) => format!("{name} is already running."),
        Notice::CloseFirst(_) => format!("Close {name} first, then press Play again."),
        Notice::Limited(seconds) => {
            let wait = wait_of(seconds);
            format!("Roblox got too many requests. Retrying in {wait}.")
        }
        Notice::NotClosed(_) => format!("Couldn't close Roblox for {name}."),
        Notice::MaybeDifferentServers => "The accounts may be in different servers.".into(),
        Notice::LoginNotSaved(_) => login_not_saved(name),
        Notice::Verify { hidden, .. } => {
            let how = if hidden {
                "Use Show window in its menu to do it."
            } else {
                "Do it in its Roblox window."
            };
            format!("Roblox wants a verification from {name}. {how}")
        }
        Notice::First(_, text) => text.replace("{name}", name),
        Notice::OtherAccount(_) => format!(
            "Roblox is logged in to another account than {name}. Close it and log in there as {name}."
        ),
        Notice::RejoinFailed(_) => {
            format!("{name} couldn't rejoin. Use Rejoin server in its menu.")
        }
        Notice::Failed(_, error) => match error {
            PlayError::LoginExpired => format!("{name} has to log in again."),
            PlayError::LoginsLocked => LOGINS_LOCKED.into(),
            PlayError::TooManyRequests => {
                format!("Roblox got too many requests. {name} didn't start.")
            }
            PlayError::NoConnection => NO_CONNECTION.into(),
            PlayError::NotInstalled => NO_ROBLOX.into(),
            PlayError::TimedOut => format!("Roblox didn't open for {name}."),
            PlayError::Because(text) => text.replace("{name}", name),
            PlayError::Other => ROBLOX_FAILED.into(),
        },
    }
}

fn wait_of(seconds: u64) -> String {
    if seconds < 120 {
        format!("{seconds}s")
    } else {
        format!("{} min", seconds.div_ceil(60))
    }
}

pub fn of_friends(notice: FriendNotice, name: &str) -> String {
    match notice {
        FriendNotice::Limited(_, seconds) => slowed_down(name, seconds),
        FriendNotice::GaveUp(_) => gave_up(name),
        FriendNotice::LoginExpired(_) => login_expired(name),
        FriendNotice::HumanCheck(_) => human_check(name),
        FriendNotice::NoConnection => NO_CONNECTION.into(),
        FriendNotice::Finished(count) => format!("All {count} accounts are friends."),
        FriendNotice::Incomplete(failed, all) => {
            format!("{failed} of {all} friendships didn't work.")
        }
    }
}

pub fn of_avatars(notice: AvatarNotice, name: &str) -> String {
    match notice {
        AvatarNotice::Limited(_, seconds) => slowed_down(name, seconds),
        AvatarNotice::GaveUp(_) => gave_up(name),
        AvatarNotice::LoginExpired(_) => login_expired(name),
        AvatarNotice::HumanCheck(_) => human_check(name),
        AvatarNotice::NoConnection => NO_CONNECTION.into(),
        AvatarNotice::Finished {
            changed,
            accounts,
            has_gaps,
        } => {
            let plural = if accounts == 1 { "" } else { "s" };
            let count = match changed == accounts {
                true => format!("{accounts} account{plural}"),
                false => format!("{changed} of {accounts} account{plural}"),
            };
            let rest = if has_gaps { ", some items missing" } else { "" };
            format!("{count} changed{rest}.")
        }
    }
}

fn slowed_down(name: &str, seconds: u64) -> String {
    let wait = wait_of(seconds);
    format!("Roblox is slowing {name} down. Retrying in {wait}.")
}

fn gave_up(name: &str) -> String {
    format!("Roblox still gets too many requests from {name}. Try again later.")
}

fn login_expired(name: &str) -> String {
    format!("{name} has to log in again.")
}

fn human_check(name: &str) -> String {
    format!("Roblox wants a human check for {name} on roblox.com.")
}

/// Why the free items couldn't be looked up.
pub fn of_items(error: WebError) -> &'static str {
    match error {
        WebError::NoConnection => NO_CONNECTION,
        _ => ROBLOX_FAILED,
    }
}

pub fn of_place(error: PlaceError) -> &'static str {
    match error {
        PlaceError::NotAPlace => NOT_A_PLACE,
        PlaceError::PrivateServer => "That's a private server link. Use Add server under its game.",
    }
}

/// Why a shared link to a private server couldn't be looked up.
pub fn of_shared_link(error: AccountError) -> &'static str {
    match error {
        AccountError::NoConnection => NO_CONNECTION,
        AccountError::Limited(_) => "Roblox got too many requests. Try again in a minute.",
        AccountError::Refused => DEAD_LINK,
        AccountError::LoginExpired | AccountError::HumanCheck | AccountError::Quitting => {
            ROBLOX_FAILED
        }
    }
}

/// Why a game couldn't be looked up.
pub fn of_game(error: WebError) -> &'static str {
    match error {
        WebError::NotFound => "This game doesn't exist.",
        WebError::NoConnection => NO_CONNECTION,
        WebError::LoginExpired | WebError::TooManyRequests(_) | WebError::Unexpected(_) => {
            ROBLOX_FAILED
        }
    }
}

pub fn of_login(error: &LoginError) -> &'static str {
    match error {
        LoginError::Full => "You can add up to 999 accounts.",
        LoginError::Web(WebError::NoConnection) => NO_CONNECTION,
        LoginError::Web(_) => ROBLOX_FAILED,
        LoginError::NoWebView => NO_WEB_VIEW,
        LoginError::Locked => LOGINS_LOCKED,
        LoginError::Window(_) => "This account couldn't be added. Try again.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamer_mode_leaves_only_the_first_letter() {
        let account = |user_id, name: &str| crate::model::Account {
            user_id,
            display_name: name.into(),
            ..Default::default()
        };
        let mut saved = Saved {
            accounts: vec![account(1, "Gamer555"), account(2, "Ödipus"), account(3, "")],
            ..Default::default()
        };
        assert_eq!(name_of(&saved, 1), "Gamer555");
        saved.settings.streamer_mode = true;
        let names = [1, 2, 3, 4].map(|user_id| name_of(&saved, user_id).into_owned());
        assert_eq!(names, ["G...", "Ö...", "", "This account"]);
    }

    #[test]
    fn notice_texts() {
        let play = |notice| of_play(notice, "NovaBuilds");
        let failed = |error| play(Notice::Failed(1, error));
        let login = |error| of_login(&LoginError::Web(error));
        for (text, expected) in [
            (
                play(Notice::Limited(15)),
                "Roblox got too many requests. Retrying in 15s.",
            ),
            (
                play(Notice::AlreadyRunning(1)),
                "NovaBuilds is already running.",
            ),
            (
                failed(PlayError::LoginExpired),
                "NovaBuilds has to log in again.",
            ),
            (
                failed(PlayError::TooManyRequests),
                "Roblox got too many requests. NovaBuilds didn't start.",
            ),
            (failed(PlayError::NoConnection), "No internet connection."),
            (failed(PlayError::NotInstalled), NO_ROBLOX),
            (
                failed(PlayError::Because("Sign in as {name} first.")),
                "Sign in as NovaBuilds first.",
            ),
            (
                failed(PlayError::TimedOut),
                "Roblox didn't open for NovaBuilds.",
            ),
            (
                failed(PlayError::Other),
                "Something went wrong at Roblox. Try again later.",
            ),
            (
                play(Notice::MaybeDifferentServers),
                "The accounts may be in different servers.",
            ),
            (
                of_place(PlaceError::NotAPlace).into(),
                "That's not a place ID or game link.",
            ),
            (
                of_place(PlaceError::PrivateServer).into(),
                "That's a private server link. Use Add server under its game.",
            ),
            (
                of_game(WebError::NotFound).into(),
                "This game doesn't exist.",
            ),
            (
                of_game(WebError::NoConnection).into(),
                "No internet connection.",
            ),
            (
                of_game(WebError::Unexpected(500)).into(),
                "Something went wrong at Roblox. Try again later.",
            ),
            (
                of_login(&LoginError::Full).into(),
                "You can add up to 999 accounts.",
            ),
            (of_login(&LoginError::NoWebView).into(), NO_WEB_VIEW),
            (
                of_login(&LoginError::Window("C:\\a\\path".into())).into(),
                "This account couldn't be added. Try again.",
            ),
            (
                login(WebError::NoConnection).into(),
                "No internet connection.",
            ),
            (
                login(WebError::TooManyRequests(None)).into(),
                "Something went wrong at Roblox. Try again later.",
            ),
            (close_first("NovaBuilds"), "Close NovaBuilds first."),
            (
                could_not_join("NovaBuilds"),
                "NovaBuilds couldn't join the game.",
            ),
            (
                not_joined_yet("NovaBuilds", false),
                "NovaBuilds hasn't joined yet. Check its Roblox window.",
            ),
            (
                not_joined_yet("NovaBuilds", true),
                "NovaBuilds hasn't joined yet. Use Show window in its menu to check it.",
            ),
            (
                play(Notice::CloseFirst(1)),
                "Close NovaBuilds first, then press Play again.",
            ),
            (
                play(Notice::LoginNotSaved(1)),
                "Couldn't save the new login of NovaBuilds. You may have to log in again.",
            ),
            (
                play(Notice::RejoinFailed(1)),
                "NovaBuilds couldn't rejoin. Use Rejoin server in its menu.",
            ),
            (
                play(Notice::NotClosed(1)),
                "Couldn't close Roblox for NovaBuilds.",
            ),
            (NOT_SAVED.into(), "Couldn't save your changes."),
            (
                CLOSE_ROBLOX_FIRST.into(),
                "Close Roblox first, then start your accounts here.",
            ),
        ] {
            assert_eq!(text, expected);
        }
    }
}
