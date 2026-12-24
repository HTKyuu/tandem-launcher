//! Makes a client's log readable for the person: what happened, and what the
//! game printed. Or everything, line by line. Secrets never get out of here.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::net::Ipv6Addr;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::log_reader::{LONGEST_REASON, Lines, LogEvent, read_line, shortened, split_line};

/// More would only slow down the page.
const MOST_LINES: usize = 1000;
/// So much of the end is read when everything is shown. That can be 20 MB.
const MOST_BYTES: u64 = 1024 * 1024;
/// In characters.
const LONGEST_TEXT: usize = 2000;
/// With the words in front of the reason.
const LONGEST_EVENT: usize = LONGEST_REASON + 20;
/// Names from this length on are also hidden next to an underscore, as in
/// `Name_Tycoon`. A shorter one could be any word.
const LONG_NAME: usize = 5;
/// What Roblox says when it kicks for idling.
const IDLE_CODE: u32 = 278;

const HIDDEN: &str = "***";
/// A value of one of these is a secret, unless it is short.
const SECRET_KEYS: [&str; 12] = [
    "ticket",
    "gameinfo",
    "token",
    "roblosecurity",
    "cookie",
    "secret",
    "password",
    "signature",
    "accesscode",
    "linkcode",
    "browsertrackerid",
    "authorization",
];
/// What can be around a key and its value: quotes, also in JSON that is itself a
/// text in JSON, and the same in a link.
const AROUND_VALUES: [&str; 7] = ["\"", "'", " ", "\\", "%22", "%20", "%5c"];
/// Between a key and its value.
const SEPARATORS: [&str; 4] = [":", "=", "%3a", "%3d"];
/// Comes before the secret of an `Authorization`.
const SCHEMES: [&str; 2] = ["bearer ", "basic "];
/// Between folders, also in a link.
const SLASHES: [&str; 4] = ["\\", "/", "%5c", "%2f"];
const SHORTEST_SECRET: usize = 8;
/// Text without a break that is so long and has digits is one too.
const LONG_SECRET: usize = 32;
/// Next to one, this is a part of it.
const SECRET_PART: usize = 12;

/// What Roblox itself writes where the prints and errors of games are.
const FROM_ROBLOX: [&str; 11] = [
    "! Joining game ",
    "AnalyticsSessionId ",
    "Begin machine id ",
    "Cache clean process ",
    "Server Prefix: ",
    "Server RobloxGitHash: ",
    "Set-Cookie ",
    "Settings Date header ",
    "Settings Date timestamp ",
    "CorePackages.",
    "CoreGui.",
];

/// How far the page has read. It only gives it back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Progress {
    /// The name of the file. A client that was started again has another one.
    log: String,
    at: u64,
    in_game: bool,
    place_id: Option<u64>,
    /// What the last line was, if it was shown. Lines can go on in the next one.
    last: Option<Kind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// It joined a game, was kicked and the like.
    Event,
    Print,
    Warning,
    Error,
    /// Only when everything is shown.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogLine {
    /// In UTC, like `2026-12-24T12:00:00.000Z`. None if it goes on from the line before.
    pub time: Option<String>,
    pub kind: Kind,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogPart {
    pub progress: Progress,
    /// These aren't the ones after `progress`, but take the place of all before.
    pub fresh: bool,
    pub lines: Vec<LogLine>,
}

/// What nobody should see in a log.
#[derive(Clone, Debug, Default)]
pub struct Hide {
    /// In lower case. What stands in its place comes second.
    words: Vec<(String, String)>,
    /// The name of the person's folder, in lower case, also as it is in a link.
    folders: Vec<String>,
}

impl Hide {
    /// `home` is the person's folder, which has their name in it.
    pub fn new(home: Option<&str>, words: Vec<(String, String)>) -> Hide {
        let home = home.filter(|home| home.len() > 3);
        let folder = home.and_then(|home| home.rsplit(['\\', '/']).next());
        let folder = folder.unwrap_or_default().to_ascii_lowercase();
        let homes = home.into_iter().flat_map(|home| {
            [
                home.into(),
                home.replace('\\', "/"),
                home.replace('\\', "\\\\"),
            ]
        });
        let homes = homes.map(|home| (home, "~".to_string()));
        let mut words: Vec<_> = homes
            .chain(words)
            .filter(|(word, _)| !word.is_empty())
            .map(|(word, instead)| (word.to_ascii_lowercase(), instead))
            .collect();
        // One can be a part of another.
        words.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
        let folders = if folder.is_empty() {
            Vec::new()
        } else {
            vec![in_link(&folder), folder]
        };
        Hide { words, folders }
    }

    pub(crate) fn clean(&self, text: &str) -> String {
        let mut text: String = text
            .chars()
            .map(|c| if c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        // Changes no byte's place.
        let mut lower = text.to_ascii_lowercase();
        for (word, instead) in &self.words {
            if lower.contains(word) {
                text = replace_word(&text, &lower, word, instead);
                lower = text.to_ascii_lowercase();
            }
        }
        let text = hide_long(&hide_values(&hide_folders(&text, &self.folders)));
        shortened(hide_addresses(&hide_ipv6(&text)), LONGEST_TEXT)
    }
}

/// Reads what is new in a log since `from`. `game` tells what a place is called.
pub fn read(
    path: &Path,
    from: Option<Progress>,
    everything: bool,
    hide: &Hide,
    game: impl Fn(u64) -> Option<String>,
) -> io::Result<LogPart> {
    let log = path.file_name().unwrap_or_default().to_string_lossy();
    // Others can write, rename and delete it meanwhile, as Rust opens files.
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let known = from.filter(|from| from.log == log && from.at <= length);
    let mut fresh = known.is_none();
    let mut progress = known.unwrap_or_else(|| Progress {
        log: log.into(),
        ..Progress::default()
    });
    let mut is_cut = false;
    if everything && length - progress.at > MOST_BYTES {
        progress.at = length - MOST_BYTES;
        (fresh, is_cut) = (true, true);
    }
    file.seek(SeekFrom::Start(progress.at))?;

    let mut shown = VecDeque::new();
    let mut lines = Lines::default();
    let mut read_to = progress.at;
    let mut chunk = vec![0; 64 * 1024];
    // Not more than there was, or it would never end with one that grows.
    let mut rest = file.take(length - progress.at);
    loop {
        let size = rest.read(&mut chunk)?;
        if size == 0 {
            break;
        }
        read_to += size as u64;
        lines.add(&chunk[..size], &mut |line| {
            if std::mem::take(&mut is_cut) {
                return;
            }
            let new = if everything {
                every_line(line, &mut progress)
            } else {
                game_line(line, &mut progress, &game)
            };
            shown.extend(new);
            if shown.len() > MOST_LINES {
                shown.pop_front();
            }
        });
    }
    // The last line may not be complete yet.
    progress.at = read_to - lines.unfinished() as u64;
    // Only now, because it takes long for all that aren't shown.
    for line in &mut shown {
        line.text = hide.clean(&line.text);
        if line.kind == Kind::Event {
            line.text = shortened(std::mem::take(&mut line.text), LONGEST_EVENT);
        }
    }
    Ok(LogPart {
        progress,
        fresh,
        lines: shown.into(),
    })
}

fn every_line(line: &str, progress: &mut Progress) -> Option<LogLine> {
    let line = line.trim_end();
    let Some((tag, message)) = split_line(line) else {
        return goes_on(line, progress.last.unwrap_or(Kind::Other));
    };
    let kind = match (tag, level_of(line)) {
        ("FLog::Error", _) | (_, "Error" | "Critical") => Kind::Error,
        ("FLog::Warning", _) | (_, "Warning") => Kind::Warning,
        _ => Kind::Other,
    };
    progress.last = Some(kind);
    let name = tag.rsplit("::").next().unwrap_or(tag);
    Some(LogLine {
        time: time_of(line),
        kind,
        text: format!("[{name}] {message}"),
    })
}

fn game_line(
    line: &str,
    progress: &mut Progress,
    game: impl Fn(u64) -> Option<String>,
) -> Option<LogLine> {
    let line = line.trim_end();
    let Some((tag, message)) = split_line(line) else {
        return goes_on(line, progress.last?);
    };
    progress.last = None;
    let (kind, text) = match read_line(line) {
        Some(event) => (Kind::Event, say(event, progress, game)?),
        None => (
            print_of(tag, message, level_of(line), progress.in_game)?,
            message.into(),
        ),
    };
    // An event has only one line.
    progress.last = Some(kind).filter(|&kind| kind != Kind::Event);
    Some(LogLine {
        time: time_of(line),
        kind,
        text,
    })
}

/// None if it says nothing new.
fn say(
    event: LogEvent,
    progress: &mut Progress,
    game: impl Fn(u64) -> Option<String>,
) -> Option<String> {
    let name = |place: Option<u64>| {
        let place = place?;
        Some(game(place).unwrap_or_else(|| format!("place {place}")))
    };
    Some(match event {
        LogEvent::Joining { place_id, .. } => {
            progress.in_game = false;
            progress.place_id = Some(place_id);
            format!("Joining {}", name(Some(place_id))?)
        }
        LogEvent::Joined => {
            progress.in_game = true;
            let name = name(progress.place_id).unwrap_or_else(|| "the game".into());
            format!("Joined {name}")
        }
        LogEvent::Left => {
            progress.in_game = false;
            "Left the game".into()
        }
        LogEvent::Teleported => "Teleported".into(),
        LogEvent::Disconnected {
            code,
            reason,
            for_idling,
        } => match (code, reason) {
            _ if code == Some(IDLE_CODE) || for_idling == Some(true) => "Kicked for idling".into(),
            (_, Some(reason)) => format!("Disconnected: {reason}"),
            (Some(code), None) => format!("Disconnected, code {code}"),
            (None, None) => "Disconnected".into(),
        },
        LogEvent::ClientDisconnect => "Connection closed".into(),
        LogEvent::ConnectionEnded => return None,
    })
}

/// What a line from the game is. None if Roblox itself wrote it.
fn print_of(tag: &str, message: &str, level: &str, in_game: bool) -> Option<Kind> {
    let kind = match tag {
        // Only Roblox's own have a level.
        "FLog::Output" if level.is_empty() => Kind::Print,
        "FLog::Warning" => Kind::Warning,
        "FLog::Error" => Kind::Error,
        _ => return None,
    };
    let from_roblox = FROM_ROBLOX.iter().any(|start| message.starts_with(start))
        || message.ends_with(" was already registered by Lua");
    (in_game && !from_roblox && !message.trim().is_empty()).then_some(kind)
}

fn goes_on(line: &str, kind: Kind) -> Option<LogLine> {
    (!line.trim().is_empty()).then(|| LogLine {
        time: None,
        kind,
        text: line.into(),
    })
}

/// The word in `time,seconds,thread,level,word [tag]`, or nothing.
fn level_of(line: &str) -> &str {
    let prefix = line.split(' ').next().unwrap_or_default();
    prefix.split(',').nth(4).unwrap_or_default()
}

fn time_of(line: &str) -> Option<String> {
    let time = line.split(',').next()?;
    let fits = |c: char| c.is_ascii_digit() || "-:.TZ".contains(c);
    (time.len() <= 30 && time.contains('T') && time.chars().all(fits)).then(|| time.into())
}

/// Replaces it where it isn't a part of a longer word. `lower` is the text in lower
/// case, as the word is.
fn replace_word(text: &str, lower: &str, word: &str, instead: &str) -> String {
    let is_long = word.chars().count() >= LONG_NAME;
    let in_word = |c: char| c.is_alphanumeric() || c == '_' && !is_long;
    let mut result = String::with_capacity(text.len());
    let mut done = 0;
    for (at, _) in lower.match_indices(word) {
        let end = at + word.len();
        let joined = lower[..at].ends_with(in_word) || lower[end..].starts_with(in_word);
        if at < done || joined {
            continue;
        }
        result.push_str(&text[done..at]);
        result.push_str(instead);
        done = end;
    }
    result + &text[done..]
}

/// As it is in a link, in lower case.
fn in_link(text: &str) -> String {
    let encoded = |byte: u8| match byte {
        b'-' | b'.' | b'_' | b'~' => char::from(byte).to_string(),
        _ if byte.is_ascii_alphanumeric() => char::from(byte).to_string(),
        _ => format!("%{byte:02x}"),
    };
    text.bytes().map(encoded).collect()
}

/// Without any of these at its start.
fn skip<'a>(mut text: &'a str, any: &[&str]) -> &'a str {
    while let Some(rest) = any.iter().find_map(|one| text.strip_prefix(one)) {
        text = rest;
    }
    text
}

/// The person's name in paths that don't start like their folder does, as in
/// `\device\harddiskvolume3\users\name`.
fn hide_folders(text: &str, folders: &[String]) -> String {
    let lower = text.to_ascii_lowercase();
    let mut result = String::with_capacity(text.len());
    let mut done = 0;
    for (at, users) in lower.match_indices("users") {
        let rest = &lower[at + users.len()..];
        let path = skip(rest, &SLASHES);
        let length = folders.iter().find_map(|folder| folder_in(path, folder));
        if let Some(length) = length.filter(|_| path.len() < rest.len()) {
            let start = text.len() - path.len();
            result.push_str(&text[done..start]);
            result.push_str(HIDDEN);
            done = start + length;
        }
    }
    result + &text[done..]
}

/// How long the folder's name at the start of the path is, also in its short form
/// like `somebo~1`. None if it is another folder.
fn folder_in(path: &str, folder: &str) -> Option<usize> {
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    if let Some(rest) = path.strip_prefix(folder) {
        return (!rest.starts_with(in_word)).then_some(folder.len());
    }
    let start: String = folder.chars().filter(|&c| c != ' ').take(6).collect();
    let rest = path.strip_prefix(&start)?.strip_prefix('~')?;
    let number = rest.find(|c: char| !c.is_ascii_digit());
    Some(start.len() + 1 + number.unwrap_or(rest.len()))
}

/// `ticket=…`, `"token": "…"` and the like.
fn hide_values(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut secrets: Vec<(usize, usize)> = SECRET_KEYS
        .iter()
        .flat_map(|key| lower.match_indices(key).map(|(at, key)| at + key.len()))
        .filter_map(|end| {
            let rest = skip(&lower[end..], &AROUND_VALUES);
            let value = SEPARATORS.iter().find_map(|one| rest.strip_prefix(one))?;
            let value = skip(skip(value, &AROUND_VALUES), &SCHEMES);
            let is_end = |c: char| c.is_whitespace() || "\"',;&()".contains(c);
            let length = value.find(is_end).unwrap_or(value.len());
            let start = lower.len() - value.len();
            (length >= SHORTEST_SECRET).then_some((start, start + length))
        })
        .collect();
    secrets.sort_unstable();
    let mut result = String::with_capacity(text.len());
    let mut done = 0;
    for (start, end) in secrets {
        if start >= done {
            result.push_str(&text[done..start]);
            result.push_str(HIDDEN);
        }
        done = done.max(end);
    }
    result + &text[done..]
}

/// Cookies and tickets: long, and without any words in them.
fn hide_long(text: &str) -> String {
    let is_part = |c: char| c.is_ascii_alphanumeric() || "_-+=%|".contains(c);
    let mut pieces: Vec<&str> = Vec::new();
    let mut start = 0;
    let mut before = None;
    for (at, c) in text.char_indices() {
        if before.is_some_and(|before| before != is_part(c)) {
            pieces.push(&text[start..at]);
            start = at;
        }
        before = Some(is_part(c));
    }
    pieces.push(&text[start..]);

    let is_mixed = |piece: &str| {
        let has = |what: fn(&char) -> bool| piece.chars().any(|c| what(&c));
        has(char::is_ascii_digit) && has(char::is_ascii_alphabetic)
    };
    let mut hidden: Vec<bool> = pieces
        .iter()
        .map(|piece| {
            piece.starts_with(is_part)
                && !crate::link::is_game_id(piece)
                && (piece.len() >= 2 * LONG_SECRET || piece.len() >= LONG_SECRET && is_mixed(piece))
        })
        .collect();
    // They can have slashes and dots in them.
    let belongs = |hidden: &[bool], at: usize, next: usize, between: usize| {
        hidden[next]
            && matches!(pieces[between], "/" | "." | "//")
            && pieces[at].len() >= SECRET_PART
            && is_mixed(pieces[at])
    };
    for at in 2..pieces.len() {
        hidden[at] |= belongs(&hidden, at, at - 2, at - 1);
    }
    for at in (0..pieces.len().saturating_sub(2)).rev() {
        hidden[at] |= belongs(&hidden, at, at + 2, at + 1);
    }
    let pieces = pieces.iter().zip(hidden);
    pieces
        .map(|(piece, hidden)| if hidden { HIDDEN } else { piece })
        .collect()
}

/// `2001:db8::1`, of servers and of the person.
fn hide_ipv6(text: &str) -> String {
    let is_part = |c: char| c.is_ascii_hexdigit() || c == ':' || c == '.';
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(is_part) {
        let end = rest[start..]
            .find(|c| !is_part(c))
            .map_or(rest.len(), |end| start + end);
        let piece = &rest[start..end];
        // The colon can belong to what is in front, as in `ip:2001:db8::1`.
        let is_apart = piece.starts_with(':') && !piece.starts_with("::");
        let from = start + usize::from(is_apart);
        let address = rest[from..end].trim_end_matches(['.', ':']);
        let joined =
            !is_apart && rest[..start].ends_with(in_word) || rest[end..].starts_with(in_word);
        result.push_str(&rest[..from]);
        if !joined && is_ipv6(address) {
            result.push_str(HIDDEN);
            result.push_str(&rest[from + address.len()..end]);
        } else {
            result.push_str(&rest[from..end]);
        }
        rest = &rest[end..];
    }
    result + rest
}

/// Also with a port. Short ones like `a::b` are rather code.
fn is_ipv6(text: &str) -> bool {
    let is_one = |text: &str| text.parse::<Ipv6Addr>().is_ok();
    let without_port = text.rsplit_once(':').map(|(address, _)| address);
    text.chars().filter(char::is_ascii_hexdigit).count() >= 5
        && (is_one(text) || without_port.is_some_and(is_one))
}

/// `128.0.0.1`, of servers and of the person.
fn hide_addresses(text: &str) -> String {
    let is_part = |c: char| c.is_ascii_digit() || c == '.';
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let end = rest[start..]
            .find(|c| !is_part(c))
            .map_or(rest.len(), |end| start + end);
        let number = rest[start..end].trim_end_matches('.');
        let groups: Vec<&str> = number.split('.').collect();
        let is_address = groups.len() == 4 && groups.iter().all(|g| g.parse::<u8>().is_ok());
        result.push_str(&rest[..start]);
        result.push_str(if is_address { HIDDEN } else { number });
        result.push_str(&rest[start + number.len()..end]);
        rest = &rest[end..];
    }
    result + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    use tempfile::{TempDir, tempdir};

    const GAME_ID: &str = "c3f1a7e2-91d4-4c1b-9a55-0123456789ab";
    const TICKET: &str = "Qk3xV9pLm2Rt7Yw1Zs8Nc4Hd6Fg0Jb5Ka3Ue9Xo2Ti7Pq1Wv8Ml4";

    fn line(second: u32, tag: &str, text: &str) -> String {
        format!("2026-12-24T12:00:{second:02}.000Z,{second}.5,6c34,6 [{tag}] {text}\r\n")
    }

    fn joined() -> String {
        line(
            1,
            "FLog::Output",
            &format!("! Joining game '{GAME_ID}' place 1818 at 10.0.0.1"),
        ) + &line(2, "FLog::Network", "serverId: 10.0.0.1|51536")
    }

    fn written(text: &str) -> (TempDir, PathBuf) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("0.1_X_Player_1_last.log");
        fs::write(&path, text).unwrap();
        (dir, path)
    }

    fn game(place: u64) -> Option<String> {
        (place == 1818).then(|| "Crossroads".into())
    }

    fn part(path: &Path, from: Option<Progress>, everything: bool) -> LogPart {
        read(path, from, everything, &Hide::default(), game).unwrap()
    }

    fn texts(part: &LogPart) -> Vec<(Kind, &str)> {
        part.lines
            .iter()
            .map(|l| (l.kind, l.text.as_str()))
            .collect()
    }

    fn clean(text: &str) -> String {
        Hide::default().clean(text)
    }

    #[test]
    fn a_game_shows_what_happened_and_what_it_printed() {
        let text = line(0, "FLog::Output", "Before the game")
            + &joined()
            + &line(3, "FLog::Graphics", "Vulkan")
            + &line(4, "FLog::Output", "Round started")
            + &line(5, "FLog::Warning", "Slow data store")
            + &line(6, "FLog::Error", "Workspace.Shop:41: attempt to index nil")
            + "Stack Begin\r\nWorkspace.Shop:41\r\n"
            + &line(7, "FLog::Graphics", "More Vulkan")
            + "of Vulkan\r\n"
            + &line(8, "FLog::Network", "Disconnect reason received: 278")
            + &line(9, "FLog::SingleSurfaceApp", "leaveUGCGameInternal")
            + &line(10, "FLog::Output", "After the game");
        let (_dir, path) = written(&text);

        let part = part(&path, None, false);

        assert_eq!(
            texts(&part),
            [
                (Kind::Event, "Joining Crossroads"),
                (Kind::Event, "Joined Crossroads"),
                (Kind::Print, "Round started"),
                (Kind::Warning, "Slow data store"),
                (Kind::Error, "Workspace.Shop:41: attempt to index nil"),
                (Kind::Error, "Stack Begin"),
                (Kind::Error, "Workspace.Shop:41"),
                (Kind::Event, "Kicked for idling"),
                (Kind::Event, "Left the game"),
            ]
        );
        assert!(part.fresh);
        assert_eq!(
            part.lines[2].time.as_deref(),
            Some("2026-12-24T12:00:04.000Z")
        );
        assert_eq!(part.lines[5].time, None);
    }

    #[test]
    fn what_roblox_itself_prints_is_left_out() {
        let own =
            "2026-12-24T12:00:04.000Z,4.5,6c34,6,Warning [FLog::Output] Hello world, CLI-1!\r\n";
        let text = joined()
            + own
            + &line(5, "FLog::Output", "Settings Date timestamp is 1")
            + &line(
                5,
                "FLog::Warning",
                "roblox.*//x.* was already registered by Lua",
            )
            + &line(6, "FLog::Output", "Hello world!");
        let (_dir, path) = written(&text);
        let part = part(&path, None, false);
        assert_eq!(texts(&part)[2..], [(Kind::Print, "Hello world!")]);
    }

    #[test]
    fn it_goes_on_where_it_stopped() {
        let whole = joined() + &line(3, "FLog::Error", "It broke") + "at line 1\r\n";
        // Also in the middle of a line, and of a character.
        let whole = whole + &line(4, "FLog::Output", "größer");
        for cut in 0..=whole.len() {
            let (_dir, path) = written("");
            fs::write(&path, &whole.as_bytes()[..cut]).unwrap();
            let first = part(&path, None, false);
            fs::write(&path, &whole).unwrap();
            let second = part(&path, Some(first.progress.clone()), false);
            assert!(!second.fresh);
            let all = [texts(&first), texts(&second)].concat();
            let texts: Vec<&str> = all.iter().map(|(_, text)| *text).collect();
            let expected = [
                "Joining Crossroads",
                "Joined Crossroads",
                "It broke",
                "at line 1",
                "größer",
            ];
            assert_eq!(texts, expected, "{cut}");
        }
    }

    #[test]
    fn another_log_starts_from_its_beginning() {
        let (_dir, path) = written(&joined());
        let first = part(&path, None, false);
        let (_dir, mut other) = written(&joined());
        fs::rename(&other, other.with_file_name("other.log")).unwrap();
        other.set_file_name("other.log");
        let second = part(&other, Some(first.progress.clone()), false);
        assert!(second.fresh);
        assert_eq!(second.lines.len(), 2);
        // Or one that was cut off.
        fs::write(&path, line(1, "FLog::Output", "x")).unwrap();
        assert!(part(&path, Some(first.progress), false).fresh);
        assert!(read(Path::new("no.log"), None, false, &Hide::default(), game).is_err());
    }

    #[test]
    fn everything_is_the_end_of_the_log_line_by_line() {
        let (_dir, path) = written(&(line(1, "FLog::Graphics", "Vulkan") + &joined()));
        let first = part(&path, None, true);
        assert_eq!(first.lines[0].text, "[Graphics] Vulkan");
        assert_eq!(first.lines.len(), 3);

        let many: String = (0..30_000)
            .map(|i| line(1, "FLog::A", &format!("line {i}")))
            .collect();
        fs::write(&path, &many).unwrap();
        let second = part(&path, Some(first.progress), true);
        // Too much is new, so it doesn't fit to what was there.
        assert!(second.fresh);
        assert_eq!(second.lines.len(), MOST_LINES);
        assert_eq!(second.lines.last().unwrap().text, "[A] line 29999");
        assert_eq!(second.progress.at, many.len() as u64);
    }

    #[test]
    fn secrets_are_hidden() {
        let cookie =
            "_|WARNING:-DO-NOT-SHARE-THIS.--Sharing-this|_0123456789ABCDEF0123456789ABCDEF0123";
        for text in [
            format!("gameinfo:{TICKET}+launchtime:1"),
            format!("\"authenticationTicket\": \"{TICKET}\""),
            format!("join {TICKET}/{TICKET} now"),
            "ticket=abcd1234&x=1".into(),
            "Token: 'abcd1234'".into(),
            format!("Cookie: {cookie}"),
            cookie.into(),
        ] {
            let clean = clean(&text);
            assert!(clean.contains(HIDDEN), "{clean}");
            for secret in [&TICKET[..12], "abcd1234", "0123456789ABCDEF"] {
                assert!(!clean.contains(secret), "{clean}");
            }
        }
        for text in [
            r#"{\"accessCode\":\"c3f1a7e2-91d4-4c1b-9a55-0123456789ab\"}"#,
            r#"{\\\"token\\\": \\\"c3f1a7e2\/91d4\\\"}"#,
            r#"{\"browserTrackerId\":3179876543210}"#,
            "x?token%3Dc3f1a7e2%26y",
            "%22ticket%22%3A%22c3f1a7e2",
            "Authorization: Bearer c3f1a7e2",
            "authorization=c3f1a7e2",
        ] {
            let clean = clean(text);
            let is_left = ["c3f1a7e2", "91d4", "3179876"].map(|part| clean.contains(part));
            assert!(clean.contains(HIDDEN) && is_left == [false; 3], "{clean}");
        }
        for (text, expected) in [
            ("to 2a02:810d:1:2:3:4:5:6|51536", "to ***|51536"),
            ("[2001:db8::1]:80", "[***]:80"),
            ("ip:2001:db8::1.", "ip:***."),
            ("2a02:810d:1:2:3:4:5:6:51536", "***"),
            ("::ffff:128.116.21.33", "***"),
        ] {
            assert_eq!(clean(text), expected);
        }
        // A piece between slashes that is too short alone.
        let split = clean(&format!("{TICKET}/Ab3dEf6hIj9k/{TICKET}"));
        assert_eq!(split, "***/***/***");
        assert_eq!(clean("from 128.116.21.33|51536."), "from ***|51536.");
    }

    #[test]
    fn what_is_no_secret_stays() {
        for text in [
            "ServerScriptService.Shop.Handler:41: attempt to index nil with 'Price'",
            "Asset (Image) \"https://assetdelivery.roblox.com/v1/asset?id=123456789\" failed",
            "Version 0.751.0.7510123, 1.2.3, 99% done, 1.5 … größer 🎮",
            "Token: 5, tokens: 123456789",
            "std::fd, a::b, DFLog::Add at 12:00:05, 1:2:3:4 aa:bb:cc:dd:ee:ff",
            GAME_ID,
            "",
        ] {
            assert_eq!(clean(text), text);
        }
        let long = clean(&"a ".repeat(3000));
        assert_eq!(long.chars().count(), LONGEST_TEXT);
    }

    #[test]
    fn names_and_the_home_folder_are_hidden_as_whole_words() {
        let words = vec![
            ("Gamer5".into(), "G...".into()),
            ("gamer55".into(), "G...".into()),
        ];
        let hide = Hide::new(Some(r"C:\Users\Somebody"), words);
        let text = r"GAMER5 killed Gamer55, not Gamer555 (Players.Gamer5.Gui) in c:\users\somebody\x C:/Users/Somebody";
        assert_eq!(
            hide.clean(text),
            r"G... killed G..., not Gamer555 (Players.G....Gui) in ~\x ~"
        );
    }

    #[test]
    fn long_names_are_also_hidden_next_to_an_underscore() {
        let words = vec![
            ("NovaBuilds".into(), "N...".into()),
            ("Red".into(), "R...".into()),
        ];
        let hide = Hide::new(None, words);
        assert_eq!(
            hide.clean("NovaBuilds_Tycoon Plot_novabuilds red_door Red"),
            "N..._Tycoon Plot_N... red_door R..."
        );
    }

    #[test]
    fn the_windows_user_name_is_hidden_in_every_path() {
        let hide = Hide::new(Some(r"C:\Users\Some Body"), Vec::new());
        for (text, expected) in [
            (
                r"\device\harddiskvolume3\users\some body\appdata",
                r"\device\harddiskvolume3\users\***\appdata",
            ),
            (r"C:\\\\Users\\\\Some Body", r"C:\\\\Users\\\\***"),
            (
                "file:///C%3A/Users/Some%20Body/x",
                "file:///C%3A/Users/***/x",
            ),
            ("C%3A%5CUsers%5CSome%20Body%5Cx", "C%3A%5CUsers%5C***%5Cx"),
            ("/Users/SOMEBO~1/", "/Users/***/"),
            ("users/some bodyguard", "users/some bodyguard"),
            (
                "users.roblox.com/v1/users/12",
                "users.roblox.com/v1/users/12",
            ),
            ("users some body", "users some body"),
        ] {
            assert_eq!(hide.clean(text), expected);
        }
    }

    #[test]
    fn a_name_at_the_end_of_a_long_reason_is_hidden_before_the_cut() {
        for filler in 90..=125 {
            let reason = format!("{} NovaBuilds did it", "x ".repeat(filler / 2));
            let text = format!("Client has been disconnected with reason: {reason}");
            let (_dir, path) = written(&line(1, "FLog::Network", &text));
            let hide = Hide::new(None, vec![("NovaBuilds".into(), "N...".into())]);
            let part = read(&path, None, false, &hide, game).unwrap();
            let shown = &part.lines[0].text;
            assert!(!shown.contains("No"), "{shown}");
            assert!(shown.chars().count() <= LONGEST_EVENT);
        }
    }

    #[test]
    fn the_end_of_a_line_that_is_too_long_never_comes_alone() {
        let long = line(
            3,
            "FLog::Output",
            &format!("{}ticket=", "x ".repeat(50_000)),
        );
        let (_dir, path) = written(&(joined() + long.trim_end()));
        for everything in [false, true] {
            fs::write(&path, joined() + long.trim_end()).unwrap();
            let first = part(&path, None, everything);
            let whole = joined() + long.trim_end() + "abc rest\r\n";
            fs::write(&path, whole + &line(4, "FLog::Output", "Next")).unwrap();
            let second = part(&path, Some(first.progress), everything);
            assert_eq!(second.lines.len(), 1);
            assert!(second.lines[0].text.ends_with("Next"));
        }
    }

    /// Reads the logs on this computer, to see how long it takes.
    #[test]
    #[ignore = "needs the logs of Roblox"]
    fn real_logs() {
        let dir = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join(r"Roblox\logs");
        for entry in fs::read_dir(dir).unwrap().flatten() {
            if !entry.file_name().to_string_lossy().contains("_Player_") {
                continue;
            }
            for everything in [false, true] {
                let began = std::time::Instant::now();
                let home = std::env::var("USERPROFILE").unwrap();
                let hide = Hide::new(Some(&home), Vec::new());
                let part = read(&entry.path(), None, everything, &hide, game).unwrap();
                let name = home.rsplit('\\').next().unwrap().to_lowercase();
                let is_there = |line: &LogLine| line.text.to_lowercase().contains(&name);
                assert!(!part.lines.iter().any(is_there), "the name is still there");
                let size = entry.metadata().unwrap().len();
                println!(
                    "{size} bytes, {} lines, {:?}",
                    part.lines.len(),
                    began.elapsed()
                );
            }
        }
    }
}
