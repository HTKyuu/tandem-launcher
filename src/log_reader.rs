//! Reads what a Roblox client is doing from the log file it writes.

use std::collections::HashSet;
use std::fs::{self, DirEntry, File};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tokio::sync::mpsc;
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use crate::link::{is_game_id, place_id};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogEvent {
    Joining {
        game_id: String,
        place_id: u64,
    },
    Joined,
    /// Roblox shows a check that only a person can solve, and doesn't join before.
    CheckShown,
    CheckSolved,
    /// The account that is on its way to a game. Only `follow` tells it.
    Account(u64),
    /// The person left the game or closes the window.
    Left,
    /// The game sends the account to another server.
    Teleported,
    /// Comes when a connection ends, also when a teleport ends one. Then it can
    /// even come after `Joined`, and is still about the server before.
    ClientDisconnect,
    /// Comes with it, but always before the next server.
    ConnectionEnded,
    /// Why Roblox ended the connection. One end can bring several of these.
    Disconnected {
        code: Option<u32>,
        /// Plain text for the person, without links and secrets. It can be long:
        /// names have to be hidden before it is cut, or half of one would stay.
        reason: Option<String>,
        /// Whether the whole sentence speaks of idling, if there is one.
        for_idling: Option<bool>,
    },
}

const READ_EVERY: Duration = Duration::from_millis(500);
/// A longer line is dropped, the lines the launcher needs are short.
const LONGEST_LINE: usize = 64 * 1024;
/// Of the reason for the person, in characters.
pub(crate) const LONGEST_REASON: usize = 120;
const LONGEST_WORD: usize = 30;
/// Numbers with this many digits are ids.
const DIGITS_OF_AN_ID: usize = 6;

/// So many bytes of a log name its account, if it is on its way to a game. Usually
/// the first 25 KB do, and the tracker is in there even earlier.
const BEGINNING: u64 = 512 * 1024;
/// The same for a client that may have waited for long before.
const LONG_BEGINNING: u64 = 8 * 1024 * 1024;
const JOIN_REPORT: &str = "FLog::GameJoinLoadTime";
const TRACKER_COOKIE: &str = "Set-Cookie RBXEventTrackerV2 detected from ";
/// How Roblox says the same on macOS.
const TRACKER_ON_MAC: &str = "(AppDelegate) web browserTrackerId = [";
const TRACKER: &str = "?suggestedBrowserTrackerId=";

/// What the page with a check tells the client.
const CHECK_EVENT: &str = "Webview handles hybrid javascript event ";
const CHECK_SHOWN: &str = r#""feature":"challengeDisplayed""#;
const CHECK_SOLVED: &str = r#""feature":"challengeCompleted""#;

/// How much earlier than the start a log may have been created.
const TOLERANCE: Duration = Duration::from_secs(2);

/// What a connection that ends writes. All of these only count from Roblox's
/// network code.
const CLIENT_DISCONNECT: &str = "Client:Disconnect";
const CONNECTION_ENDED: &str = "Time to disconnect replication data:";
/// Public reports say that these tell why, with a number or a sentence. No log on
/// the computer this was made on had one, not even at a teleport. If a real kick
/// turns out to write something else, this is the place for it.
const REASON_CODES: [&str; 2] = [
    "Sending disconnect with reason:",
    "Disconnect reason received:",
];
const REASON_SENTENCE: &str = "Client has been disconnected with reason:";
/// One of these is in a sentence about idling, in English or German.
const IDLE_WORDS: [&str; 4] = ["idle", "inactiv", "inaktiv", "untätig"];

/// What a line of the log says. The text of a line can come from chat and
/// scripts, so everything counts only where Roblox itself writes it.
pub fn read_line(line: &str) -> Option<LogEvent> {
    let (tag, message) = split_line(line)?;
    match tag {
        "FLog::Output" => read_join(message),
        "FLog::Network" if message.starts_with("serverId:") => Some(LogEvent::Joined),
        "FLog::SingleSurfaceApp" if message.starts_with("leaveUGCGameInternal") => {
            Some(LogEvent::Left)
        }
        "FLog::SessionTransitionFSM" if message.starts_with("Teleported") => {
            Some(LogEvent::Teleported)
        }
        "FLog::NewWebView2Browser" => read_check(message),
        _ if is_network(tag) => read_end(message),
        _ => None,
    }
}

/// Quotes inside of a value have a backslash, so a value can't look like a feature.
fn read_check(message: &str) -> Option<LogEvent> {
    let event = message.strip_prefix(CHECK_EVENT)?;
    if event.contains(CHECK_SHOWN) {
        Some(LogEvent::CheckShown)
    } else {
        event
            .contains(CHECK_SOLVED)
            .then_some(LogEvent::CheckSolved)
    }
}

/// `FLog::Network`, `DFLog::NetworkClient` and the like.
fn is_network(tag: &str) -> bool {
    let name = tag.strip_prefix('D').unwrap_or(tag);
    name.starts_with("FLog::Network")
}

/// What it says about the end of a connection.
fn read_end(message: &str) -> Option<LogEvent> {
    if message.starts_with(CLIENT_DISCONNECT) {
        return Some(LogEvent::ClientDisconnect);
    }
    if message.starts_with(CONNECTION_ENDED) {
        return Some(LogEvent::ConnectionEnded);
    }
    let mut codes = REASON_CODES.iter();
    let sentence = match codes.find_map(|start| message.strip_prefix(start)) {
        Some(text) => {
            let mut parts = text.trim_start().split(|c: char| !c.is_ascii_digit());
            if let Some(code) = parts.next().and_then(|digits| digits.parse().ok()) {
                return Some(LogEvent::Disconnected {
                    code: Some(code),
                    reason: None,
                    for_idling: None,
                });
            }
            // Words instead of a number.
            text
        }
        None => message.strip_prefix(REASON_SENTENCE)?,
    };
    Some(LogEvent::Disconnected {
        code: None,
        reason: plain_reason(sentence),
        for_idling: speaks_of_idling(sentence),
    })
}

/// Sober writes this in front of what Roblox says.
const OF_SOBER: &str = "info: Roblox: ";

/// The tag and the message of `time,seconds,thread,level[,word] [tag] message`.
pub(crate) fn split_line(line: &str) -> Option<(&str, &str)> {
    let line = line.strip_prefix(OF_SOBER).unwrap_or(line);
    let (prefix, rest) = line.trim_end().split_once(" [")?;
    if prefix.contains(char::is_whitespace) || prefix.split(',').count() < 4 {
        return None;
    }
    rest.split_once("] ")
}

/// None without a sentence.
fn speaks_of_idling(sentence: &str) -> Option<bool> {
    let sentence = sentence.trim().to_lowercase();
    let speaks = IDLE_WORDS.iter().any(|word| sentence.contains(word));
    (!sentence.is_empty()).then_some(speaks)
}

/// Leaves out what looks like a link, an id, a ticket or a cookie. None if nothing
/// is left.
fn plain_reason(sentence: &str) -> Option<String> {
    let words = sentence.split_whitespace().filter(|word| is_harmless(word));
    let reason = words.collect::<Vec<_>>().join(" ");
    let reason: String = reason.chars().filter(|c| !c.is_control()).collect();
    (!reason.is_empty()).then_some(reason)
}

/// At most so many characters.
pub(crate) fn shortened(mut text: String, most: usize) -> String {
    if text.chars().count() > most {
        let cut = text.char_indices().nth(most.saturating_sub(1));
        text.truncate(cut.map_or(0, |(cut, _)| cut));
        text.push('…');
    }
    text
}

/// Links have a slash, a dot between letters or a colon inside, and tickets and
/// cookies are long.
fn is_harmless(word: &str) -> bool {
    let chars: Vec<char> = word.chars().collect();
    let is_joined = |three: &[char]| {
        let [before, middle, after] = three else {
            return false;
        };
        let is_dot = *middle == '.' && before.is_alphabetic() && after.is_alphabetic();
        is_dot || *middle == ':' && !(before.is_numeric() && after.is_numeric())
    };
    let is_id = |digits: &[char]| digits.iter().all(char::is_ascii_digit);
    chars.len() <= LONGEST_WORD
        && !word.contains(['/', '\\'])
        && !chars.windows(DIGITS_OF_AN_ID).any(is_id)
        && !chars.windows(3).any(is_joined)
}

fn read_join(message: &str) -> Option<LogEvent> {
    let (game_id, rest) = message
        .strip_prefix("! Joining game '")?
        .split_once("' place ")?;
    let place_id = place_id(rest.split(' ').next()?).ok()?;
    is_game_id(game_id).then(|| LogEvent::Joining {
        game_id: game_id.into(),
        place_id,
    })
}

/// The newest player log created since `started` that isn't `taken` yet.
pub fn find_log(dir: &Path, started: SystemTime, taken: &HashSet<PathBuf>) -> Option<PathBuf> {
    let earliest = started - TOLERANCE;
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| is_player_log(&entry.file_name().to_string_lossy()))
        .filter_map(|entry| Some((entry.metadata().ok()?.created().ok()?, entry.path())))
        .filter(|(created, path)| *created >= earliest && !taken.contains(path))
        .max()
        .map(|(_, path)| path)
}

/// The log of a client that nobody shares its folders with: the newest one there that
/// was written to since `started` and in which Roblox itself says something. The first
/// folder that has one counts.
pub fn find_own_log(folders: &[PathBuf], started: SystemTime) -> Option<PathBuf> {
    let newest = |folder: &PathBuf| {
        fs::read_dir(folder)
            .ok()?
            .flatten()
            // Not for one that only points to another one.
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter(|entry| is_own_log(&entry.file_name().to_string_lossy()))
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .filter(|(modified, path)| *modified + COARSE >= started && says_something(path))
            .max()
            .map(|(_, path)| path)
    };
    folders.iter().find_map(newest)
}

/// The time of a file can be a little older than the clock.
const COARSE: Duration = Duration::from_millis(20);

fn is_own_log(name: &str) -> bool {
    name.ends_with(".log") && !name.contains("CrashHandler")
}

fn says_something(log: &Path) -> bool {
    let mut beginning = Vec::new();
    let read = File::open(log).and_then(|log| log.take(BEGINNING).read_to_end(&mut beginning));
    let mut does = false;
    Lines::default().add(&beginning, &mut |line| does |= split_line(line).is_some());
    read.is_ok() && does
}

/// What tells a client's log from the others.
#[derive(Clone, Copy, Debug)]
pub struct Owner {
    pub user_id: u64,
    /// The number in the link that opened it. No other client has it.
    pub tracker: u64,
}

/// The one of the player logs created since `started` that says it is the owner's:
/// by its tracker right after it was opened, or by its account once that is on its
/// way to a game. Reads only the beginning of each, and none that is `taken`.
pub fn find_log_of(
    dir: &Path,
    owner: Owner,
    started: SystemTime,
    taken: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let is_new = |entry: &DirEntry| {
        let created = entry.metadata().and_then(|entry| entry.created());
        created.is_ok_and(|created| created >= started - TOLERANCE)
    };
    find_log_with(dir, taken, |entry| {
        is_new(entry) && is_log_of(&entry.path(), owner, BEGINNING)
    })
}

/// The same for a client that waited in the tray before it took over the owner's
/// start: its log is older than that, but was `written` to since.
pub fn find_older_log_of(
    dir: &Path,
    owner: Owner,
    written: SystemTime,
    taken: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let is_in_use = |entry: &DirEntry| {
        // The folder itself only learns the time once the file is closed.
        let modified = File::open(entry.path()).and_then(|log| log.metadata()?.modified());
        modified.is_ok_and(|modified| modified >= written - TOLERANCE)
    };
    find_log_with(dir, taken, |entry| {
        is_in_use(entry) && is_log_of(&entry.path(), owner, LONG_BEGINNING)
    })
}

fn find_log_with(
    dir: &Path,
    taken: &HashSet<PathBuf>,
    is_it: impl Fn(&DirEntry) -> bool,
) -> Option<PathBuf> {
    let mut logs = fs::read_dir(dir).ok()?.flatten();
    let log = logs.find(|entry| {
        is_player_log(&entry.file_name().to_string_lossy())
            && !taken.contains(&entry.path())
            && is_it(entry)
    })?;
    Some(log.path())
}

fn is_log_of(log: &Path, owner: Owner, most: u64) -> bool {
    let mut beginning = Vec::new();
    let read = File::open(log).and_then(|log| log.take(most).read_to_end(&mut beginning));
    let (mut tracker, mut account) = (None, None);
    Lines::default().add(&beginning, &mut |line| {
        tracker = tracker.or_else(|| read_tracker(line));
        account = account.or_else(|| read_account(line));
    });
    let is_it = tracker == Some(owner.tracker) || account == Some(owner.user_id);
    read.is_ok() && is_it
}

fn read_tracker(line: &str) -> Option<u64> {
    let (tag, message) = split_line(line)?;
    if tag == "FLog::Output"
        && let Some(id) = message.strip_prefix(TRACKER_ON_MAC)
    {
        return id.trim_end().strip_suffix("].")?.parse().ok();
    }
    let address = message.strip_prefix(TRACKER_COOKIE)?;
    let (_, digits) = address.split_once(TRACKER)?;
    digits.parse().ok().filter(|_| tag == "FLog::Warning")
}

fn read_account(line: &str) -> Option<u64> {
    let (tag, message) = split_line(line)?;
    let report = message.strip_prefix("Report game_join_loadtime:")?;
    let mut parts = report.split(',').filter(|_| tag == JOIN_REPORT);
    let digits = parts.find_map(|part| part.trim().strip_prefix("userid:"))?;
    digits.parse().ok()
}

fn is_player_log(name: &str) -> bool {
    name.contains("_Player_") && name.ends_with("_last.log") && !name.contains("CrashHandler")
}

/// Sends what the log says, from its start on, until the receiver is gone.
/// The file may be missing at first.
pub async fn follow(path: PathBuf, tx: mpsc::Sender<LogEvent>) {
    follow_every(READ_EVERY, path, tx).await;
}

async fn follow_every(every: Duration, path: PathBuf, tx: mpsc::Sender<LogEvent>) {
    let mut log = Log::new(path);
    loop {
        let reading = spawn_blocking(move || {
            let events = log.read_new();
            (log, events)
        });
        let Ok((returned, events)) = reading.await else {
            return;
        };
        log = returned;
        for event in events {
            if tx.send(event).await.is_err() {
                return;
            }
        }
        tokio::select! {
            () = tx.closed() => return,
            () = sleep(every) => {}
        }
    }
}

/// A log file that Roblox may still be writing.
struct Log {
    path: PathBuf,
    /// Stays open, so a renamed file is still followed.
    file: Option<File>,
    lines: Lines,
}

impl Log {
    fn new(path: PathBuf) -> Log {
        Log {
            path,
            file: None,
            lines: Lines::default(),
        }
    }

    /// The events since the last call. A file that can't be read now is tried
    /// again next time.
    fn read_new(&mut self) -> Vec<LogEvent> {
        let mut events = Vec::new();
        if self.file.is_none() {
            // Rust opens files so that others can write, rename and delete them.
            self.file = File::open(&self.path).ok();
        }
        if let Some(file) = &mut self.file {
            if is_shorter(file).unwrap_or(false) && file.rewind().is_ok() {
                self.lines = Lines::default();
            }
            let mut chunk = vec![0; LONGEST_LINE];
            while let Ok(length @ 1..) = file.read(&mut chunk) {
                let mut hear = |line: &str| {
                    let account = || read_account(line).map(LogEvent::Account);
                    events.extend(read_line(line).or_else(account));
                };
                self.lines.add(&chunk[..length], &mut hear);
            }
        }
        events
    }
}

/// Whether the file ends before the position up to which it was read.
fn is_shorter(file: &mut File) -> io::Result<bool> {
    Ok(file.metadata()?.len() < file.stream_position()?)
}

/// Puts lines together from pieces of any size.
#[derive(Default)]
pub(crate) struct Lines {
    /// The beginning of a line whose end hasn't been read yet.
    unfinished: Vec<u8>,
    /// The current line got too long, so the rest of it is skipped too.
    too_long: bool,
    /// How much of the current line there was, also if it is skipped.
    read: usize,
}

impl Lines {
    /// Calls `each` with every line that is complete.
    pub(crate) fn add(&mut self, bytes: &[u8], each: &mut impl FnMut(&str)) {
        for piece in bytes.split_inclusive(|&byte| byte == b'\n') {
            self.too_long |= self.unfinished.len() + piece.len() > LONGEST_LINE;
            if self.too_long {
                self.unfinished.clear();
            } else {
                self.unfinished.extend_from_slice(piece);
            }
            self.read += piece.len();
            if piece.ends_with(b"\n") {
                self.read = 0;
                each(&String::from_utf8_lossy(&self.unfinished));
                self.unfinished.clear();
                self.too_long = false;
            }
        }
    }

    /// How many bytes wait for the end of their line.
    pub(crate) fn unfinished(&self) -> usize {
        self.read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::FileTimes;
    use std::io::Write;
    #[cfg(target_os = "macos")]
    use std::os::darwin::fs::FileTimesExt;
    #[cfg(windows)]
    use std::os::windows::fs::FileTimesExt;

    use tokio::task::JoinHandle;
    use tokio::time::timeout;

    const GAME_ID: &str = "c3f1a7e2-91d4-4c1b-9a55-0123456789ab";
    const OTHER_GAME_ID: &str = "0a1b2c3d-4e5f-6789-abcd-ef0123456789";
    const START: &str = "2026-12-23T12:11:25.367Z,1.267578,6c34,6";
    const SERVER_LINE: &str =
        "2026-12-23T12:11:25.451Z,1.351578,2020,7 [FLog::Network] serverId: 10.0.0.1|51536\r\n";

    fn joining(game_id: &str, place_id: u64) -> LogEvent {
        LogEvent::Joining {
            game_id: game_id.into(),
            place_id,
        }
    }

    fn join_line(tag: &str) -> String {
        format!("{START} [{tag}] ! Joining game '{GAME_ID}' place 4820173365 at 10.0.0.1")
    }

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/logs")
            .join(name)
    }

    fn events_in(name: &str) -> Vec<LogEvent> {
        let text = fs::read_to_string(sample(name)).unwrap();
        text.lines().filter_map(read_line).collect()
    }

    #[test]
    fn reads_join_line() {
        let expected = Some(joining(GAME_ID, 4820173365));
        assert_eq!(read_line(&join_line("FLog::Output")), expected);

        // Some lines have a word after the last number.
        let with_word = join_line("FLog::Output").replacen(",6 [", ",6,Info [", 1);
        assert_eq!(read_line(&with_word), expected);
        assert_eq!(read_line(&format!("{with_word}\r")), expected);
    }

    #[test]
    fn ignores_chat_that_looks_like_a_join() {
        let real = join_line("FLog::Output");
        let message = real.split_once("] ").unwrap().1;
        for line in [
            join_line("FLog::CreatorOutput"),
            format!("{START} [FLog::Output] Player1: {message}"),
            format!("{START} [FLog::Output]  {message}"),
            format!("{START} [FLog::Chat] [FLog::Output] {message}"),
            format!("[FLog::Output] {message}"),
            format!("Player1 says [FLog::Output] {message}"),
        ] {
            assert_eq!(read_line(&line), None, "{line}");
        }
    }

    #[test]
    fn ignores_a_join_with_a_bad_id_or_place() {
        for message in [
            "! Joining game 'abc' place 1818 at 10.0.0.1".to_string(),
            format!("! Joining game '{GAME_ID}0' place 1818 at 10.0.0.1"),
            format!("! Joining game '{GAME_ID}&x=1' place 1818 at 10.0.0.1"),
            format!("! Joining game '{GAME_ID}' place 0 at 10.0.0.1"),
            format!("! Joining game '{GAME_ID}' place 18a at 10.0.0.1"),
            format!("! Joining game '{GAME_ID}' place 99999999999999999999 at 10.0.0.1"),
            format!("! Joining game '{GAME_ID}' place 9007199254740992 at 10.0.0.1"),
            format!("! Joining game '{GAME_ID}'"),
        ] {
            let line = format!("{START} [FLog::Output] {message}");
            assert_eq!(read_line(&line), None, "{line}");
        }
    }

    #[test]
    fn second_join_line_wins() {
        assert_eq!(
            events_in("teleport.log"),
            [
                joining(GAME_ID, 4820173365),
                LogEvent::Joined,
                LogEvent::ConnectionEnded,
                joining(OTHER_GAME_ID, 1818),
                LogEvent::Joined,
            ]
        );
    }

    #[test]
    fn tells_leaving_from_a_connection_that_ended() {
        for (message, event) in [
            (
                "[FLog::SingleSurfaceApp] leaveUGCGameInternal",
                LogEvent::Left,
            ),
            (
                "[DFLog::NetworkClient] Client:Disconnect",
                LogEvent::ClientDisconnect,
            ),
            (
                "[FLog::Network] Time to disconnect replication data: 0.012",
                LogEvent::ConnectionEnded,
            ),
            (
                "[FLog::SessionTransitionFSM] Teleported.",
                LogEvent::Teleported,
            ),
        ] {
            let line = format!("{START} {message}");
            assert_eq!(read_line(&line), Some(event), "{line}");
        }
    }

    fn disconnected(code: Option<u32>, reason: Option<&str>) -> Option<LogEvent> {
        Some(LogEvent::Disconnected {
            code,
            reason: reason.map(String::from),
            for_idling: reason.map(|_| true),
        })
    }

    #[test]
    fn a_sentence_tells_whether_it_was_for_idling() {
        for (sentence, expected) in [
            (
                "You were disconnected for being IDLE 20 minutes",
                Some(true),
            ),
            ("Kicked for inactivity", Some(true)),
            ("20 Minuten Inaktivität", Some(true)),
            ("Du warst UNTÄTIG", Some(true)),
            ("You were kicked by the game", Some(false)),
            // Also if none of it is shown.
            ("https://evil.example/x", Some(false)),
            ("https://evil.example/idle", Some(true)),
            ("  ", None),
        ] {
            let line = format!("{START} [FLog::Network] {REASON_SENTENCE} {sentence}");
            let Some(LogEvent::Disconnected { for_idling, .. }) = read_line(&line) else {
                panic!("{line}");
            };
            assert_eq!(for_idling, expected, "{sentence}");
        }
    }

    #[test]
    fn reads_why_it_was_disconnected() {
        let idle = "You were disconnected for being idle 20 minutes";
        let sentence = format!("Client has been disconnected with reason: {idle}");
        for (message, event) in [
            (
                "Sending disconnect with reason: 278",
                disconnected(Some(278), None),
            ),
            (
                "Disconnect reason received: 267",
                disconnected(Some(267), None),
            ),
            (
                "Disconnect reason received: 278, bye",
                disconnected(Some(278), None),
            ),
            (
                "Disconnect reason received: Idle",
                disconnected(None, Some("Idle")),
            ),
            ("Disconnect reason received:", disconnected(None, None)),
            (&sentence, disconnected(None, Some(idle))),
            (
                "Client has been disconnected with reason: ",
                disconnected(None, None),
            ),
        ] {
            for tag in ["FLog::Network", "DFLog::NetworkClient"] {
                let line = format!("{START} [{tag}] {message}\r\n");
                assert_eq!(read_line(&line), event, "{line}");
            }
        }
    }

    #[test]
    fn words_instead_of_a_number_are_a_sentence() {
        for start in REASON_CODES {
            let line = format!("{START} [FLog::Network] {start} Kicked by the game");
            let expected = LogEvent::Disconnected {
                code: None,
                reason: Some("Kicked by the game".into()),
                for_idling: Some(false),
            };
            assert_eq!(read_line(&line), Some(expected), "{line}");
        }
    }

    #[test]
    fn chat_cannot_fake_a_kick() {
        for message in [
            "Sending disconnect with reason: 278",
            "Disconnect reason received: 278",
            "Client has been disconnected with reason: idle",
            "Client:Disconnect",
            "Time to disconnect replication data: 0.012",
            "Teleported.",
        ] {
            for text in [
                format!("{START} [FLog::Output] {message}"),
                format!("{START} [FLog::CreatorOutput] {message}"),
                format!("{START} [FLog::Chat] {message}"),
                format!("{START} [FLog::Chat] [FLog::Network] {message}"),
                format!("{START} [FLog::Network] Player1: {message}"),
                format!("{START} [Network] {message}"),
                format!("[FLog::Network] {message}"),
                format!("Player1 says [FLog::Network] {message}"),
            ] {
                assert_eq!(read_line(&text), None, "{text}");
            }
        }
    }

    #[test]
    fn a_reason_is_short_and_without_links_and_secrets() {
        let ticket = "A1b2C3d4".repeat(20);
        let long = "word ".repeat(100);
        for (sentence, expected) in [
            ("  Too \t many   deaths. ", Some("Too many deaths.")),
            ("Round 1.5 is over", Some("Round 1.5 is over")),
            (
                "Banned, see https://evil.example/x?a=1 or discord.gg/abc now",
                Some("Banned, see or now"),
            ),
            ("roblox-player:1+gameinfo:abc", None),
            (".ROBLOSECURITY=_|WARNING:-DO-NOT-SHARE-THIS.--abc", None),
            (&format!("Bad ticket {ticket}"), Some("Bad ticket")),
            ("a\u{7}b", Some("ab")),
            ("Player 1234567 in ab123456c left", Some("Player in left")),
            ("Error 12345 at 10:30", Some("Error 12345 at 10:30")),
            ("Go to /games/x or C:\\Users\\me now", Some("Go to or now")),
            (" ", None),
        ] {
            assert_eq!(plain_reason(sentence).as_deref(), expected, "{sentence}");
        }

        let short = shortened(plain_reason(&long).unwrap(), LONGEST_REASON);
        assert_eq!(short.chars().count(), LONGEST_REASON);
        assert!(short.ends_with('…'));
        assert_eq!(shortened("öäü".into(), 3), "öäü");
        assert_eq!(shortened("öäüß".into(), 3), "öä…");
    }

    /// On Linux nobody can say when a file was created, and there each client has its
    /// own logs.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn finds_newest_free_player_log() {
        let dir = tempfile::tempdir().unwrap();
        let started = SystemTime::now();
        let add = |name: &str, created: SystemTime| {
            let path = dir.path().join(name);
            let file = File::create(&path).unwrap();
            file.set_times(FileTimes::new().set_created(created))
                .unwrap();
            path
        };
        let second = Duration::from_secs(1);
        add("0.751_1_Player_A_last.log", started - 3 * second);
        let early = add("0.751_2_Player_B_last.log", started - second);
        let late = add("0.751_3_Player_C_last.log", started + second);
        let taken = add("0.751_4_Player_D_last.log", started + 2 * second);
        add(
            "0.751_5_Player_E_CrashHandler_last.log",
            started + 3 * second,
        );
        add("0.751_6_Studio_F_last.log", started + 3 * second);

        let find = |taken: &[&PathBuf]| {
            let taken = taken.iter().map(|&path| path.clone()).collect();
            find_log(dir.path(), started, &taken)
        };
        assert_eq!(find(&[&taken]), Some(late.clone()));
        assert_eq!(find(&[&taken, &late]), Some(early.clone()));
        assert_eq!(find(&[&taken, &late, &early]), None);
        assert_eq!(
            find_log(&dir.path().join("missing"), started, &HashSet::new()),
            None
        );
    }

    #[test]
    fn a_log_of_its_own_is_the_newest_with_words_of_roblox() {
        let dir = tempfile::tempdir().unwrap();
        let started = SystemTime::now();
        let second = Duration::from_secs(1);
        let folders = ["engine", "sober"].map(|name| dir.path().join(name));
        let add = |folder: usize, name: &str, modified: SystemTime, text: &str| {
            fs::create_dir_all(&folders[folder]).unwrap();
            let path = folders[folder].join(name);
            fs::write(&path, text).unwrap();
            let file = File::options().write(true).open(&path).unwrap();
            file.set_times(FileTimes::new().set_modified(modified))
                .unwrap();
            path
        };
        let find = || find_own_log(&folders, started);
        assert_eq!(find(), None);

        let sober = format!("info: app: started\ninfo: Roblox: {SERVER_LINE}");
        let of_sober = add(1, "latest.log", started + second, &sober);
        add(1, "other.log", started + 2 * second, "info: app: started\n");
        add(1, "2_CrashHandler.log", started + 3 * second, SERVER_LINE);
        assert_eq!(find(), Some(of_sober));

        // Of an earlier client.
        add(0, "1_last.log", started - second, SERVER_LINE);
        let engine = add(0, "2_last.log", started + second, SERVER_LINE);
        add(0, "notes.txt", started + 2 * second, SERVER_LINE);
        assert_eq!(find(), Some(engine));
    }

    #[test]
    fn reads_what_sober_passes_on() {
        let line = format!("info: Roblox: {SERVER_LINE}");
        assert_eq!(read_line(&line), Some(LogEvent::Joined));
        assert_eq!(
            read_line(&format!("info: Roblox: info: Roblox: {SERVER_LINE}")),
            None
        );
        assert_eq!(read_line(&format!("info: app: {SERVER_LINE}")), None);
    }

    #[test]
    fn finds_the_log_of_an_account() {
        let dir = tempfile::tempdir().unwrap();
        let started = SystemTime::now();
        let report = |tag: &str, user_id: u64| {
            format!(
                "2026-12-24T10:46:19.515Z,1.515804,8ec0,6 [{tag}] Report game_join_loadtime: \
                 placeid:1818, join_time:0.2, universeid:13, referral_page:, \
                 sid:c3f1a7e2, clienttime:1798109179.5, userid:{user_id}, \n"
            )
        };
        let add = |name: &str, text: String| {
            let path = dir.path().join(name);
            fs::write(&path, format!("{}\n{text}", "x".repeat(20_000))).unwrap();
            path
        };
        let old = add("0.751_1_Player_A_last.log", report(JOIN_REPORT, 1000001));
        let first = add("0.751_2_Player_B_last.log", report(JOIN_REPORT, 1000001));
        let second = add("0.751_3_Player_C_last.log", report(JOIN_REPORT, 1000002));
        // Not on its way yet, or somebody only wrote it in the chat.
        add("0.751_4_Player_D_last.log", String::new());
        add("0.751_5_Player_E_last.log", report("FLog::Output", 1000003));

        let taken = HashSet::from([old]);
        let owner = |user_id| Owner {
            user_id,
            tracker: 100000000007,
        };
        let find = |user_id| find_log_of(dir.path(), owner(user_id), started, &taken);
        assert_eq!(find(1000001), Some(first));
        assert_eq!(find(1000002), Some(second.clone()));
        assert_eq!(find(1000003), None);
        assert_eq!(find(100000), None);
        let later = started + 10 * TOLERANCE;
        let find_later = |user_id| find_log_of(dir.path(), owner(user_id), later, &taken);
        assert_eq!(find_later(1000002), None);
        // One that is older, but only now got its account.
        let find_older = || find_older_log_of(dir.path(), owner(1000002), later, &taken);
        assert_eq!(find_older(), None);
        let log = File::options().append(true).open(&second).unwrap();
        log.set_modified(later).unwrap();
        assert_eq!(find_older(), Some(second));
        assert_eq!(find_later(1000002), None);

        // Before it names an account.
        let tracked = |tag: &str, tracker: u64| {
            format!(
                "2026-12-28T17:27:40.210Z,1.210958,6074,6,Warning [{tag}] Set-Cookie \
                 RBXEventTrackerV2 detected from https://apis.roblox.com/browser-tracker-api/\
                 device/initialize?suggestedBrowserTrackerId={tracker}\r\n"
            )
        };
        let its = tracked("FLog::Output", 100000000007) + &tracked("FLog::Warning", 100000000008);
        add("0.751_6_Player_F_last.log", its);
        assert_eq!(find(1000004), None);
        let its = add(
            "0.751_7_Player_G_last.log",
            tracked("FLog::Warning", 100000000007),
        );
        assert_eq!(find(1000004), Some(its));
    }

    #[test]
    fn reads_the_tracker_as_roblox_says_it_on_a_mac() {
        let line = |tag: &str, text: &str| {
            format!("2026-12-16T19:01:02.345Z,0.345678,1f2,6 [{tag}] {text}")
        };
        let text = "(AppDelegate) web browserTrackerId = [111000111].";
        assert_eq!(read_tracker(&line("FLog::Output", text)), Some(111000111));
        assert_eq!(read_tracker(&line("FLog::Other", text)), None);
        for other in [
            "(AppDelegate) web browserTrackerId = [].",
            "(AppDelegate) web browserTrackerId = [1 2].",
            "(AppDelegate) web browserTrackerId = [12",
        ] {
            assert_eq!(read_tracker(&line("FLog::Output", other)), None);
        }
    }

    #[test]
    fn tells_when_roblox_wants_a_person() {
        let line = |tag: &str, feature: &str, data: &str| {
            format!(
                "2026-12-28T17:27:31.713Z,3.713804,7f54,6,Warning [{tag}] Webview handles hybrid \
                 javascript event {{\"moduleID\":\"Navigation\",\"functionName\":\
                 \"navigateToFeature\",\"params\":{{\"params\":{{\"feature\":\"{feature}\",\
                 \"data\":{{{data}}}}}}},\"callbackID\":\"0a1b\"}}"
            )
        };
        let web = "FLog::NewWebView2Browser";
        for (feature, event) in [
            ("challengePageLoaded", None),
            ("challengeDisplayed", Some(LogEvent::CheckShown)),
            ("challengeInvalidated", None),
            ("challengeCompleted", Some(LogEvent::CheckSolved)),
        ] {
            assert_eq!(read_line(&line(web, feature, "")), event, "{feature}");
            assert_eq!(read_line(&line("FLog::Output", feature, "")), None);
        }
        let faked = r#""text":"\"feature\":\"challengeDisplayed\" "#;
        assert_eq!(read_line(&line(web, "other", faked)), None);
    }

    fn follow_fast(path: &Path) -> (mpsc::Receiver<LogEvent>, JoinHandle<()>) {
        let (tx, rx) = mpsc::channel(8);
        let every = Duration::from_millis(10);
        (rx, tokio::spawn(follow_every(every, path.into(), tx)))
    }

    async fn next(events: &mut mpsc::Receiver<LogEvent>) -> LogEvent {
        timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("no event came")
            .expect("following ended")
    }

    #[tokio::test]
    async fn follows_a_log_from_the_start() {
        let (mut events, _) = follow_fast(&sample("join_and_leave.log"));

        assert_eq!(next(&mut events).await, LogEvent::Account(1000001));
        assert_eq!(next(&mut events).await, joining(GAME_ID, 4820173365));
        assert_eq!(next(&mut events).await, LogEvent::Joined);
        assert_eq!(next(&mut events).await, LogEvent::Left);
    }

    #[tokio::test]
    async fn follows_lines_split_across_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let mut file = File::create(&path).unwrap();
        let (mut events, _) = follow_fast(&path);

        // Each part starts with a whole line, so its event tells that the
        // beginning of the next line has been read too.
        let line = join_line("FLog::Output");
        let (first, second) = line.split_at(70);
        write!(file, "{SERVER_LINE}{first}").unwrap();
        assert_eq!(next(&mut events).await, LogEvent::Joined);

        // The two bytes of the ö come in different reads.
        let output = format!("{START} [FLog::Output] ö\r\n");
        let (before, after) = output.as_bytes().split_at(output.find('ö').unwrap() + 1);
        write!(file, "{second}\r\n").unwrap();
        file.write_all(before).unwrap();
        assert_eq!(next(&mut events).await, joining(GAME_ID, 4820173365));

        file.write_all(after).unwrap();
        file.write_all(SERVER_LINE.as_bytes()).unwrap();
        assert_eq!(next(&mut events).await, LogEvent::Joined);
    }

    #[tokio::test]
    async fn drops_a_line_that_is_too_long() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        // Long enough that the end of the line comes in a read of its own.
        let filler = "x".repeat(2 * LONGEST_LINE);
        let end_of_line = join_line("FLog::Output");
        fs::write(&path, format!("{filler}{end_of_line}\r\n{SERVER_LINE}")).unwrap();

        let (mut events, _) = follow_fast(&path);

        assert_eq!(next(&mut events).await, LogEvent::Joined);
    }

    #[tokio::test]
    async fn waits_for_the_file_and_never_blocks_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let (mut events, _) = follow_fast(&path);
        tokio::time::sleep(Duration::from_millis(50)).await;

        fs::write(&path, SERVER_LINE).unwrap();
        assert_eq!(next(&mut events).await, LogEvent::Joined);

        // Roblox can still rename, write and delete it.
        let renamed = dir.path().join("renamed");
        fs::rename(&path, &renamed).unwrap();
        let mut file = File::options().append(true).open(&renamed).unwrap();
        writeln!(
            file,
            "{START} [FLog::SingleSurfaceApp] leaveUGCGameInternal"
        )
        .unwrap();
        assert_eq!(next(&mut events).await, LogEvent::Left);
        fs::remove_file(&renamed).unwrap();
    }

    #[tokio::test]
    async fn starts_again_when_the_log_gets_shorter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        // The unfinished line at the end is gone too.
        fs::write(&path, format!("{SERVER_LINE}{SERVER_LINE}unfinished")).unwrap();
        let (mut events, _) = follow_fast(&path);
        for _ in 0..2 {
            assert_eq!(next(&mut events).await, LogEvent::Joined);
        }

        fs::write(&path, format!("{}\r\n", join_line("FLog::Output"))).unwrap();

        assert_eq!(next(&mut events).await, joining(GAME_ID, 4820173365));
    }

    #[tokio::test]
    async fn stops_when_nobody_listens() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["missing", "empty"] {
            let path = dir.path().join(name);
            if name == "empty" {
                File::create(&path).unwrap();
            }
            let (tx, events) = mpsc::channel(8);
            let following = tokio::spawn(follow_every(Duration::from_secs(60), path, tx));
            tokio::time::sleep(Duration::from_millis(50)).await;

            drop(events);

            let ended = timeout(Duration::from_secs(5), following).await;
            ended.expect("still following").unwrap();
        }
    }
}
