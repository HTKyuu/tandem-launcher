//! Reads what a Roblox client is doing from the log file it writes.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tokio::sync::mpsc;
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use crate::link::{is_game_id, place_id};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogEvent {
    Joining { game_id: String, place_id: u64 },
    Player { user_id: u64 },
    Joined,
    Left,
}

const READ_EVERY: Duration = Duration::from_millis(500);
/// A longer line is dropped, the lines the launcher needs are short.
const LONGEST_LINE: usize = 64 * 1024;

/// How much earlier than the start a log may have been created.
const TOLERANCE: Duration = Duration::from_secs(2);

/// What a line of the log says. The text of a line can come from chat and
/// scripts, so a join counts only where Roblox itself writes it.
pub fn read_line(line: &str) -> Option<LogEvent> {
    let (tag, message) = split_line(line)?;
    match tag {
        "FLog::Output" => read_join(message),
        "FLog::GameJoinLoadTime" => read_player(message),
        "FLog::Network" if message.starts_with("serverId:") => Some(LogEvent::Joined),
        "FLog::Network" if message.starts_with("Time to disconnect replication data:") => {
            Some(LogEvent::Left)
        }
        "FLog::SingleSurfaceApp" if message.starts_with("leaveUGCGameInternal") => {
            Some(LogEvent::Left)
        }
        _ => None,
    }
}

/// The tag and the message of `time,seconds,thread,level[,word] [tag] message`.
fn split_line(line: &str) -> Option<(&str, &str)> {
    let (prefix, rest) = line.trim_end().split_once(" [")?;
    if prefix.contains(char::is_whitespace) || prefix.split(',').count() < 4 {
        return None;
    }
    rest.split_once("] ")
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

fn read_player(message: &str) -> Option<LogEvent> {
    let user_id = message
        .strip_prefix("Report game_join_loadtime:")?
        .split(',')
        .find_map(|field| field.trim().strip_prefix("userid:"))?
        .parse()
        .ok()?;
    Some(LogEvent::Player { user_id })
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
                self.lines.add(&chunk[..length], &mut events);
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
struct Lines {
    /// The beginning of a line whose end hasn't been read yet.
    unfinished: Vec<u8>,
    /// The current line got too long, so the rest of it is skipped too.
    too_long: bool,
}

impl Lines {
    fn add(&mut self, bytes: &[u8], events: &mut Vec<LogEvent>) {
        for piece in bytes.split_inclusive(|&byte| byte == b'\n') {
            self.too_long |= self.unfinished.len() + piece.len() > LONGEST_LINE;
            if self.too_long {
                self.unfinished.clear();
            } else {
                self.unfinished.extend_from_slice(piece);
            }
            if piece.ends_with(b"\n") {
                events.extend(read_line(&String::from_utf8_lossy(&self.unfinished)));
                self.unfinished.clear();
                self.too_long = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::FileTimes;
    use std::io::Write;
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
                LogEvent::Player { user_id: 1000001 },
                LogEvent::Joined,
                LogEvent::Left,
                joining(OTHER_GAME_ID, 1818),
                LogEvent::Joined,
            ]
        );
    }

    #[test]
    fn reads_user_id() {
        let line = format!(
            "{START} [FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:4820173365, \
             universeid:1234567890, referral_page:RequestGame"
        );
        assert_eq!(read_line(&line), None);
        assert_eq!(
            read_line(&format!("{line}, userid:1000001, ")),
            Some(LogEvent::Player { user_id: 1000001 })
        );
        assert_eq!(
            read_line(&format!("{line}, userid:1000001")),
            Some(LogEvent::Player { user_id: 1000001 })
        );
    }

    #[test]
    fn left_and_disconnected_are_left() {
        for message in [
            "[FLog::Network] Time to disconnect replication data: 0.012",
            "[FLog::SingleSurfaceApp] leaveUGCGameInternal",
        ] {
            let line = format!("{START} {message}");
            assert_eq!(read_line(&line), Some(LogEvent::Left), "{line}");
        }
    }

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

        assert_eq!(
            next(&mut events).await,
            LogEvent::Player { user_id: 1000001 }
        );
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
