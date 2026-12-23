//! A test program that shows whether the parts work together with two real
//! accounts. Only built with the feature `proof`, and deleted in Task 9.

use std::collections::HashSet;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cookie::time::OffsetDateTime;
use serde::Serialize;
use tauri::{AppHandle, Builder, Manager, State, WindowEvent, Wry};
use tokio::sync::{mpsc, watch};
use tokio::task::{block_in_place, spawn_blocking};
use tokio::time::{Instant, interval_at, sleep, timeout_at};

use crate::link::{PlaceError, Target, launch_link, parse_place};
use crate::lock::{Lock, LockState};
use crate::log_reader::{LogEvent, find_log, follow, read_line};
use crate::login::{self, LoginError};
use crate::model::{Account, Secret};
use crate::processes::{self, StartError};
use crate::storage::Store;
use crate::web::{Web, WebError};

const EVENT_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/target/proof/events.txt");
/// How long A has, once its Roblox is open, until its game id is known.
const GAME_ID_WITHIN: Duration = Duration::from_secs(60);
const SAVE_TRIES: usize = 5;
const SAVE_PAUSE: Duration = Duration::from_millis(300);
const REPORT_EVERY: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    A,
    B,
}

impl Who {
    fn from_index(index: usize) -> Option<Who> {
        [Who::A, Who::B].get(index).copied()
    }

    fn other(self) -> Who {
        match self {
            Who::A => Who::B,
            Who::B => Who::A,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftHow {
    Left,
    Disconnected,
    Unclear,
}

/// Where an account is started. The number stands for a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goal {
    NoGame,
    AnyServer,
    Server(usize),
}

/// How opening Roblox for an account went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    At(Instant),
    No,
    /// Its start took too long, but it may still appear.
    MaybeLater,
}

/// Something that happened. It has no room for text, so no name, id, ticket or
/// link can get into the event file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    LockHeld,
    LockBusy,
    RobloxMustClose,
    TwoAccountsNeeded,
    AccountSaved,
    NoAccountAdded,
    AccountsFull,
    LoginCheckFailed(WebError),
    LoginWindowFailed,
    BadPlace(PlaceError),
    StillOpen(Who),
    Starting(Who, Goal),
    LoginExpired(Who),
    NoTicket(Who, WebError),
    RenewedLoginLost(Who),
    TicketReceived(Who),
    /// With whether Fishstrap was chosen for it.
    RobloxStarted(Who, bool),
    NotStarted(Who, StartError),
    Stopped(Who),
    LogFound(Who),
    NoLog(Who),
    NoGameId,
    ANotRunning,
    AMayOpenLater,
    Joining {
        who: Who,
        server: usize,
        right_place: Option<bool>,
    },
    Joined(Who),
    UserMatches(Who, bool),
    SameServer(bool),
    Left(Who, LeftHow),
    StillRunning(Who, bool, Duration),
    Ended(Who, Duration),
    ClosingBoth,
}

impl Event {
    fn text(self) -> String {
        let yes_no = |yes| if yes { "yes" } else { "no" };
        match self {
            Event::LockHeld => "The launcher has the window lock.".into(),
            Event::LockBusy => "Roblox has the window lock, not the launcher.".into(),
            Event::RobloxMustClose => "Not started: the launcher doesn't have the window lock. \
                 First close Roblox completely, also in the tray next to the clock."
                .into(),
            Event::TwoAccountsNeeded => "Not started: add two accounts first.".into(),
            Event::AccountSaved => "An account logged in and was saved.".into(),
            Event::NoAccountAdded => "No account was added.".into(),
            Event::AccountsFull => "No account was added: there are 50 already.".into(),
            Event::LoginCheckFailed(error) => {
                format!("No account was added: {}", web_error(error))
            }
            Event::LoginWindowFailed => {
                "No account was added: the login window or saving the login failed.".into()
            }
            Event::BadPlace(PlaceError::PrivateServer) => {
                "Not started: private server links don't work here.".into()
            }
            Event::BadPlace(PlaceError::NotAPlace) => {
                "Not started: that's not a place ID or game link.".into()
            }
            Event::StillOpen(who) => {
                format!("Not started: the Roblox of {who:?} is still running. Close it first.")
            }
            Event::Starting(who, Goal::NoGame) => format!("{who:?}: starting without a game."),
            Event::Starting(who, Goal::AnyServer) => {
                format!("{who:?}: starting with the place only.")
            }
            Event::Starting(who, Goal::Server(server)) => {
                format!("{who:?}: starting with the place and the game ID of server {server}.")
            }
            Event::LoginExpired(who) => format!(
                "{who:?}: not started, this account has to log in again. Use Add account for that."
            ),
            Event::NoTicket(who, error) => {
                format!("{who:?}: not started, no ticket. {}", web_error(error))
            }
            Event::RenewedLoginLost(who) => format!(
                "{who:?}: Roblox renewed the login, but it couldn't be saved. \
                 This account may have to log in again."
            ),
            Event::TicketReceived(who) => format!("{who:?}: ticket received."),
            Event::RobloxStarted(who, fishstrap) => format!(
                "{who:?}: Roblox started. Fishstrap was chosen: {}.",
                yes_no(fishstrap)
            ),
            Event::NotStarted(who, StartError::NotInstalled) => {
                format!("{who:?}: not started, Roblox isn't installed or can't be opened.")
            }
            Event::NotStarted(who, StartError::TimedOut) => {
                format!(
                    "{who:?}: Roblox didn't open within 2 minutes. It may still open. Close it \
                     completely, also in the tray next to the clock, before the next try."
                )
            }
            Event::Stopped(who) => {
                format!("{who:?}: not started, because you pressed Close both.")
            }
            Event::LogFound(who) => format!("{who:?}: log found."),
            Event::NoLog(who) => format!("{who:?}: no log found."),
            Event::NoGameId => {
                "There was no game ID from A within 60 seconds, so B gets the place only. \
                 They may be on different servers."
                    .into()
            }
            Event::ANotRunning => "A isn't running, so there is no game ID for B.".into(),
            Event::AMayOpenLater => {
                "B: not started, because A's Roblox may still open and get mixed up with B's."
                    .into()
            }
            Event::Joining {
                who,
                server,
                right_place: None,
            } => format!("{who:?}: joins server {server}."),
            Event::Joining {
                who,
                server,
                right_place: Some(right),
            } => format!(
                "{who:?}: joins server {server}. The place is the chosen one: {}.",
                yes_no(right)
            ),
            Event::Joined(who) => format!("{who:?}: joined the game."),
            Event::UserMatches(who, matches) => format!(
                "{who:?}: the user ID in the log matches the account: {}.",
                yes_no(matches)
            ),
            Event::SameServer(same) => {
                format!("B is on the same server as A: {}.", yes_no(same))
            }
            Event::Left(who, LeftHow::Left) => format!("{who:?}: left the game."),
            Event::Left(who, LeftHow::Disconnected) => {
                format!("{who:?}: disconnected from the game.")
            }
            Event::Left(who, LeftHow::Unclear) => {
                format!("{who:?}: left the game or was disconnected.")
            }
            Event::StillRunning(who, running, time) => format!(
                "{who:?}: Roblox is still running: {}, for {} minutes.",
                yes_no(running),
                time.as_secs() / 60
            ),
            Event::Ended(who, time) => format!(
                "{who:?}: Roblox ended after {} min {} s.",
                time.as_secs() / 60,
                time.as_secs() % 60
            ),
            Event::ClosingBoth => "Closing both.".into(),
        }
    }
}

fn web_error(error: WebError) -> String {
    match error {
        WebError::LoginExpired => "Roblox didn't accept the login.".into(),
        WebError::TooManyRequests => "Roblox got too many requests. Try again later.".into(),
        WebError::NoConnection => "There is no connection to Roblox.".into(),
        WebError::NotFound => "Roblox didn't find it.".into(),
        WebError::Unexpected(status) => {
            format!("Roblox gave an unexpected answer (status {status}).")
        }
    }
}

/// What is known about both windows. The numbers of the servers are their
/// places in `game_ids`, from 1.
#[derive(Default)]
struct Windows {
    game_ids: Vec<String>,
    slots: [Slot; 2],
}

/// One account's window.
#[derive(Default)]
struct Slot {
    pid: Option<u32>,
    user_id: u64,
    place_id: Option<u64>,
    /// The server it went to last, unless it was in there and left.
    server: Option<usize>,
    stage: Stage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// In no game. A join it was trying may have failed.
    #[default]
    Outside,
    Joining,
    InGame,
}

impl Windows {
    fn slot(&self, who: Who) -> &Slot {
        &self.slots[who as usize]
    }

    fn slot_mut(&mut self, who: Who) -> &mut Slot {
        &mut self.slots[who as usize]
    }

    fn number(&mut self, game_id: &str) -> usize {
        let known = self
            .game_ids
            .iter()
            .position(|known| known.eq_ignore_ascii_case(game_id));
        let index = known.unwrap_or_else(|| {
            self.game_ids.push(game_id.into());
            self.game_ids.len() - 1
        });
        index + 1
    }

    fn game_id(&self, who: Who) -> Option<String> {
        let slot = self.slot(who);
        let number = slot.server.filter(|_| slot.stage != Stage::Outside)?;
        self.game_ids.get(number - 1).cloned()
    }

    /// Notes what the log of a window says. `how` counts only for `Left`.
    fn heard(&mut self, who: Who, event: LogEvent, how: LeftHow) -> Vec<Event> {
        match event {
            LogEvent::Joining { game_id, place_id } => {
                let server = self.number(&game_id);
                let slot = self.slot_mut(who);
                slot.server = Some(server);
                slot.stage = Stage::Joining;
                let right_place = slot.place_id.map(|chosen| chosen == place_id);
                vec![Event::Joining {
                    who,
                    server,
                    right_place,
                }]
            }
            LogEvent::Player { user_id } => {
                vec![Event::UserMatches(who, user_id == self.slot(who).user_id)]
            }
            LogEvent::Joined => {
                self.slot_mut(who).stage = Stage::InGame;
                let mut events = vec![Event::Joined(who)];
                let (slot, other) = (self.slot(who), self.slot(who.other()));
                if other.stage == Stage::InGame
                    && let (Some(server), Some(other)) = (slot.server, other.server)
                {
                    events.push(Event::SameServer(server == other));
                }
                events
            }
            LogEvent::Left => {
                let slot = self.slot_mut(who);
                // While joining, this can also be a late line about the server
                // before. Then `Joined` still comes and needs the new one.
                if slot.stage == Stage::InGame {
                    slot.server = None;
                }
                slot.stage = Stage::Outside;
                vec![Event::Left(who, how)]
            }
        }
    }
}

/// Opens A, then B on A's server if its game id gets known in time.
async fn start_in_order<F: Future<Output = Opened>>(
    place_id: Option<u64>,
    mut windows: watch::Receiver<Windows>,
    open: impl Fn(Who, Target) -> F,
    say: impl Fn(Event),
) {
    let mut target = Target {
        place_id,
        game_id: None,
    };
    let opened = open(Who::A, target.clone()).await;
    if opened == Opened::MaybeLater {
        // B could be taken for A then, or get A's log.
        return say(Event::AMayOpenLater);
    }
    if place_id.is_some() {
        if let Opened::At(opened) = opened {
            let a_settled = |windows: &Windows| {
                windows.game_id(Who::A).is_some() || windows.slot(Who::A).pid.is_none()
            };
            let waited = timeout_at(opened + GAME_ID_WITHIN, windows.wait_for(a_settled)).await;
            match waited.map(|settled| settled.ok().and_then(|now| now.game_id(Who::A))) {
                Ok(Some(game_id)) => target.game_id = Some(game_id),
                Ok(None) => say(Event::ANotRunning),
                Err(_) => say(Event::NoGameId),
            }
        } else {
            say(Event::ANotRunning);
        }
    }
    open(Who::B, target).await;
}

/// Which of the two lines the leave number `nth` (from 0) in the log was.
fn how_left(log: &str, nth: usize) -> LeftHow {
    let mut leaves = log
        .lines()
        .filter(|line| read_line(line) == Some(LogEvent::Left));
    match leaves.nth(nth) {
        Some(line) if line.contains("] leaveUGCGameInternal") => LeftHow::Left,
        Some(_) => LeftHow::Disconnected,
        None => LeftHow::Unclear,
    }
}

/// The list on the page and the file with the same events.
struct Events {
    /// None if it can't be written.
    file: Option<File>,
    list: Vec<Shown>,
}

#[derive(Clone, Serialize)]
struct Shown {
    /// Milliseconds since 1970.
    at: u64,
    text: String,
}

impl Events {
    /// Starts a new part in the file, after those of earlier runs.
    fn open(path: &Path) -> Events {
        let mut events = Events {
            file: open_to_append(path).ok(),
            list: Vec::new(),
        };
        let now = OffsetDateTime::now_utc();
        events.write(&format!(
            "\n===== Run of {}, times in UTC =====",
            now.date()
        ));
        events
    }

    fn add(&mut self, event: Event) {
        let now = OffsetDateTime::now_utc();
        let text = event.text();
        let (hour, minute, second) = now.time().as_hms();
        self.write(&format!("{hour:02}:{minute:02}:{second:02} {text}"));
        self.show(now, text);
    }

    fn show(&mut self, at: OffsetDateTime, text: String) {
        let at = at.unix_timestamp() as u64 * 1000;
        self.list.push(Shown { at, text });
    }

    /// Writes the line at once, there is no buffer in between.
    fn write(&mut self, line: &str) {
        let Some(file) = &mut self.file else {
            return;
        };
        if file.write_all(format!("{line}\n").as_bytes()).is_err() {
            self.file = None;
        }
    }
}

fn open_to_append(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

struct Proof {
    store: Store,
    web: Web,
    lock: watch::Receiver<LockState>,
    events: Mutex<Events>,
    windows: watch::Sender<Windows>,
    /// The logs that already belong to a window.
    taken: Mutex<HashSet<PathBuf>>,
    /// True while something starts, so that only one start runs at a time.
    starting: AtomicBool,
    /// Close both was pressed during a start, so nothing more is opened.
    stop: AtomicBool,
    /// Roblox may be renewing a login right now, so the program stays open.
    asking: AtomicBool,
}

/// Set to false again when dropped, however the start ends.
struct OneStart(Arc<Proof>);

impl Drop for OneStart {
    fn drop(&mut self) {
        self.0.starting.store(false, Ordering::SeqCst);
    }
}

impl Proof {
    fn say(&self, event: Event) {
        locked(&self.events).add(event);
    }

    /// A and B, or fewer.
    fn accounts(&self) -> Vec<Account> {
        let mut accounts = self.store.saved().accounts;
        accounts.truncate(2);
        accounts
    }

    /// Reserves the one start there may be. None if one runs already, or if the
    /// accounts can't be started now.
    fn begin(self: &Arc<Self>, who: &[Who]) -> Option<OneStart> {
        if self.starting.swap(true, Ordering::SeqCst) {
            return None;
        }
        let start = OneStart(self.clone());
        self.stop.store(false, Ordering::SeqCst);
        let open = who
            .iter()
            .find(|&&who| self.windows.borrow().slot(who).pid.is_some());
        let refused = if *self.lock.borrow() != LockState::Held {
            Event::RobloxMustClose
        } else if let Some(&who) = open {
            Event::StillOpen(who)
        } else if who.iter().any(|&who| who as usize >= self.accounts().len()) {
            Event::TwoAccountsNeeded
        } else {
            return Some(start);
        };
        self.say(refused);
        None
    }

    /// Starts Roblox for one account and follows its log.
    async fn open(self: Arc<Self>, who: Who, target: Target, use_fishstrap: bool) -> Opened {
        let Some(Account { user_id, .. }) = self.accounts().into_iter().nth(who as usize) else {
            return Opened::No;
        };
        if self.stopped(who) {
            return Opened::No;
        }
        self.say(Event::Starting(who, self.goal(&target)));
        let Some(ticket) = self.ticket(who, user_id).await else {
            return Opened::No;
        };
        if self.stopped(who) {
            return Opened::No;
        }

        let now = since_1970();
        let started = SystemTime::now();
        let link = launch_link(&ticket, &target, now, now);
        let pid = match processes::start(&link, use_fishstrap).await {
            Ok(opened) => opened.pid,
            Err(error) => {
                self.say(Event::NotStarted(who, error));
                return match error {
                    StartError::NotInstalled => Opened::No,
                    StartError::TimedOut => Opened::MaybeLater,
                };
            }
        };
        let opened = Instant::now();
        self.windows.send_modify(|windows| {
            *windows.slot_mut(who) = Slot {
                pid: Some(pid),
                user_id,
                place_id: target.place_id,
                ..Slot::default()
            };
        });
        self.say(Event::RobloxStarted(who, use_fishstrap));
        tokio::spawn(self.clone().watch_window(who, pid, opened));

        match self.log_of(who, started, opened).await {
            Some(log) => {
                self.say(Event::LogFound(who));
                tokio::spawn(self.clone().follow_log(who, log));
            }
            None => self.say(Event::NoLog(who)),
        }
        Opened::At(opened)
    }

    fn stopped(&self, who: Who) -> bool {
        let stopped = self.stop.load(Ordering::SeqCst);
        if stopped {
            self.say(Event::Stopped(who));
        }
        stopped
    }

    fn goal(&self, target: &Target) -> Goal {
        match (target.place_id, &target.game_id) {
            (None, _) => Goal::NoGame,
            (Some(_), None) => Goal::AnyServer,
            (Some(_), Some(game_id)) => {
                let mut number = 0;
                self.windows
                    .send_modify(|windows| number = windows.number(game_id));
                Goal::Server(number)
            }
        }
    }

    async fn ticket(&self, who: Who, user_id: u64) -> Option<Secret> {
        let Some(session) = self.store.session(user_id) else {
            self.login_expired(who, user_id);
            return None;
        };
        self.asking.store(true, Ordering::SeqCst);
        let reply = self.web.ticket(&session).await;
        // Before anything else, also if the call failed: the old login may no
        // longer work.
        if let Some(renewed) = &reply.new_session
            && !saved(|| block_in_place(|| self.store.set_session(user_id, renewed))).await
        {
            self.say(Event::RenewedLoginLost(who));
        }
        self.asking.store(false, Ordering::SeqCst);
        match reply.value {
            Ok(ticket) => {
                self.say(Event::TicketReceived(who));
                Some(ticket)
            }
            Err(WebError::LoginExpired) => {
                self.login_expired(who, user_id);
                None
            }
            Err(error) => {
                self.say(Event::NoTicket(who, error));
                None
            }
        }
    }

    fn login_expired(&self, who: Who, user_id: u64) {
        // Only for the page. The event says it too if this can't be saved.
        let _ = block_in_place(|| {
            self.store.update(|saved| {
                for account in &mut saved.accounts {
                    account.needs_login |= account.user_id == user_id;
                }
            })
        });
        self.say(Event::LoginExpired(who));
    }

    /// The log of the window that was just opened, as soon as there is one.
    async fn log_of(&self, who: Who, started: SystemTime, opened: Instant) -> Option<PathBuf> {
        let folder = PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Roblox/logs");
        while opened.elapsed() < GAME_ID_WITHIN && self.windows.borrow().slot(who).pid.is_some() {
            {
                let mut taken = locked(&self.taken);
                if let Some(log) = find_log(&folder, started, &taken) {
                    taken.insert(log.clone());
                    return Some(log);
                }
            }
            sleep(Duration::from_millis(500)).await;
        }
        None
    }

    /// Reports what the log says until the window is closed.
    async fn follow_log(self: Arc<Self>, who: Who, log: PathBuf) {
        let mut windows = self.windows.subscribe();
        let (sender, mut heard) = mpsc::channel(16);
        tokio::spawn(follow(log.clone(), sender));
        let mut leaves = 0;
        loop {
            let event = tokio::select! {
                biased;
                event = heard.recv() => event,
                _ = windows.wait_for(|windows| windows.slot(who).pid.is_none()) => None,
            };
            let Some(event) = event else {
                return;
            };
            let mut how = LeftHow::Unclear;
            if event == LogEvent::Left {
                let log = log.clone();
                let read = move || {
                    let bytes = fs::read(log).unwrap_or_default();
                    how_left(&String::from_utf8_lossy(&bytes), leaves)
                };
                how = spawn_blocking(read).await.unwrap_or(LeftHow::Unclear);
                leaves += 1;
            }
            let mut events = Vec::new();
            self.windows
                .send_modify(|windows| events = windows.heard(who, event, how));
            for event in events {
                self.say(event);
            }
        }
    }

    /// Reports how long this Roblox is running, and its end.
    async fn watch_window(self: Arc<Self>, who: Who, pid: u32, opened: Instant) {
        let mut reports = interval_at(opened + REPORT_EVERY, REPORT_EVERY);
        let gone = gone(pid);
        tokio::pin!(gone);
        loop {
            tokio::select! {
                () = &mut gone => break,
                _ = reports.tick() => {
                    let running = !is_gone(pid, processes::roblox_pids).await;
                    self.say(Event::StillRunning(who, running, opened.elapsed()));
                }
            }
        }
        let time = opened.elapsed();
        // Time to read the end of the log, so that comes first in the events.
        sleep(Duration::from_secs(2)).await;
        self.say(Event::Ended(who, time));
        self.windows
            .send_modify(|windows| *windows.slot_mut(who) = Slot::default());
    }
}

/// Tries to save a few times. False if it never worked.
async fn saved(save: impl Fn() -> io::Result<()>) -> bool {
    for _ in 1..SAVE_TRIES {
        if save().is_ok() {
            return true;
        }
        sleep(SAVE_PAUSE).await;
    }
    save().is_ok()
}

/// Whether the process is missing in the list twice in a row. Once isn't enough:
/// the list is also empty if Windows can't tell.
async fn is_gone(pid: u32, running: impl Fn() -> HashSet<u32>) -> bool {
    if running().contains(&pid) {
        return false;
    }
    sleep(Duration::from_millis(500)).await;
    !running().contains(&pid)
}

/// Returns when this Roblox has ended.
async fn gone(pid: u32) {
    loop {
        processes::ended(pid).await;
        // `ended` also returns if Windows refuses to let it watch the process.
        if is_gone(pid, processes::roblox_pids).await {
            return;
        }
        sleep(Duration::from_secs(1)).await;
    }
}

fn since_1970() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.unwrap_or_default().as_millis() as u64
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Adds the proof to the app: its commands and what they need.
pub fn add_to(builder: Builder<Wry>) -> Builder<Wry> {
    builder
        .invoke_handler(tauri::generate_handler![
            proof_state,
            proof_add_account,
            proof_start_both,
            proof_open,
            proof_close_both
        ])
        .on_window_event(|window, event| {
            // It lasts seconds. Closing the program then would lose the new login.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
                && window.state::<Arc<Proof>>().asking.load(Ordering::SeqCst)
            {
                api.prevent_close();
            }
        })
        .setup(|app| {
            let proof = Arc::new(Proof {
                store: Store::open(&app.path().app_data_dir()?),
                web: Web::new(),
                lock: app.state::<Lock>().changes(),
                events: Mutex::new(Events::open(Path::new(EVENT_FILE))),
                windows: watch::Sender::new(Windows::default()),
                taken: Mutex::default(),
                starting: AtomicBool::new(false),
                stop: AtomicBool::new(false),
                asking: AtomicBool::new(false),
            });
            app.manage(proof.clone());
            tauri::async_runtime::spawn(report_lock(proof));
            Ok(())
        })
}

async fn report_lock(proof: Arc<Proof>) {
    let mut lock = proof.lock.clone();
    loop {
        let state = *lock.borrow_and_update();
        proof.say(match state {
            LockState::Held => Event::LockHeld,
            LockState::Busy => Event::LockBusy,
        });
        if lock.changed().await.is_err() {
            return;
        }
    }
}

/// What the page shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageState {
    lock_held: bool,
    starting: bool,
    accounts: Vec<PageAccount>,
    more_accounts: bool,
    /// False if the events are only on the page.
    file_works: bool,
    events: Vec<Shown>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageAccount {
    display_name: String,
    needs_login: bool,
    open: bool,
}

type SharedProof<'a> = State<'a, Arc<Proof>>;

#[tauri::command(async)]
fn proof_state(proof: SharedProof<'_>) -> PageState {
    let accounts = proof.store.saved().accounts;
    let more_accounts = accounts.len() > 2;
    let windows = proof.windows.borrow();
    let accounts = accounts
        .into_iter()
        .zip(&windows.slots)
        .map(|(account, slot)| PageAccount {
            display_name: account.display_name,
            needs_login: account.needs_login,
            open: slot.pid.is_some(),
        })
        .collect();
    let events = locked(&proof.events);
    PageState {
        lock_held: *proof.lock.borrow() == LockState::Held,
        starting: proof.starting.load(Ordering::SeqCst),
        accounts,
        more_accounts,
        file_works: events.file.is_some(),
        events: events.list.clone(),
    }
}

/// The error is a reason for the page only: it can hold a path.
#[tauri::command]
async fn proof_add_account(app: AppHandle, proof: SharedProof<'_>) -> Result<(), String> {
    let (event, result) = match login::add_account(&app, &proof.store, &proof.web).await {
        Ok(Some(_)) => (Event::AccountSaved, Ok(())),
        Ok(None) => (Event::NoAccountAdded, Ok(())),
        Err(LoginError::Full) => (Event::AccountsFull, Ok(())),
        Err(LoginError::Web(error)) => (Event::LoginCheckFailed(error), Ok(())),
        Err(LoginError::Window(reason)) => (Event::LoginWindowFailed, Err(reason)),
    };
    proof.say(event);
    result
}

#[tauri::command(async)]
fn proof_start_both(proof: SharedProof<'_>, place: String, use_fishstrap: bool) {
    let Some(start) = proof.begin(&[Who::A, Who::B]) else {
        return;
    };
    let place_id = match parse_place(&place) {
        Ok(place_id) => place_id,
        Err(error) => return proof.say(Event::BadPlace(error)),
    };
    let proof = proof.inner().clone();
    // On its own, so that nothing on the page can break off a request.
    tauri::async_runtime::spawn(async move {
        let _start = start;
        start_in_order(
            place_id,
            proof.windows.subscribe(),
            |who, target| proof.clone().open(who, target, use_fishstrap),
            |event| proof.say(event),
        )
        .await;
    });
}

#[tauri::command(async)]
fn proof_open(proof: SharedProof<'_>, index: usize, use_fishstrap: bool) {
    let Some(who) = Who::from_index(index) else {
        return;
    };
    let Some(start) = proof.begin(&[who]) else {
        return;
    };
    let proof = proof.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _start = start;
        proof.open(who, Target::default(), use_fishstrap).await;
    });
}

#[tauri::command]
async fn proof_close_both(proof: SharedProof<'_>) -> Result<(), ()> {
    proof.stop.store(true, Ordering::SeqCst);
    proof.say(Event::ClosingBoth);
    let [a, b] = [Who::A, Who::B].map(|who| proof.windows.borrow().slot(who).pid);
    let close = async |pid: Option<u32>| {
        if let Some(pid) = pid {
            processes::close(pid).await;
        }
    };
    tokio::join!(close(a), close(b));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use tempfile::tempdir;

    const GAME_ID: &str = "c3f1a7e2-91d4-4c1b-9a55-0123456789ab";
    const OTHER_GAME_ID: &str = "0a1b2c3d-4e5f-6789-abcd-ef0123456789";
    const PLACE: u64 = 4820173365;

    fn joining(game_id: &str, place_id: u64) -> LogEvent {
        LogEvent::Joining {
            game_id: game_id.into(),
            place_id,
        }
    }

    /// Both windows open, for the users 1000001 (A) and 1000002 (B).
    fn both_open() -> Windows {
        let mut windows = Windows::default();
        for (who, user_id) in [(Who::A, 1000001), (Who::B, 1000002)] {
            *windows.slot_mut(who) = Slot {
                pid: Some(1),
                user_id,
                place_id: Some(PLACE),
                ..Slot::default()
            };
        }
        windows
    }

    fn texts(windows: &mut Windows, who: Who, event: LogEvent) -> Vec<String> {
        let events = windows.heard(who, event, LeftHow::Left);
        events.into_iter().map(Event::text).collect()
    }

    #[test]
    fn events_say_what_happened_without_ids() {
        let mut windows = both_open();
        assert_eq!(
            texts(&mut windows, Who::A, joining(GAME_ID, PLACE)),
            ["A: joins server 1. The place is the chosen one: yes."]
        );
        assert_eq!(
            texts(&mut windows, Who::A, LogEvent::Player { user_id: 1000001 }),
            ["A: the user ID in the log matches the account: yes."]
        );
        assert_eq!(
            texts(&mut windows, Who::A, LogEvent::Joined),
            ["A: joined the game."]
        );
        assert_eq!(
            texts(&mut windows, Who::B, joining(OTHER_GAME_ID, 1818)),
            ["B: joins server 2. The place is the chosen one: no."]
        );
        assert_eq!(
            texts(&mut windows, Who::B, LogEvent::Joined),
            ["B: joined the game.", "B is on the same server as A: no.",]
        );
        assert_eq!(
            texts(&mut windows, Who::B, LogEvent::Player { user_id: 1000001 }),
            ["B: the user ID in the log matches the account: no."]
        );
        assert_eq!(
            texts(&mut windows, Who::B, LogEvent::Left),
            ["B: left the game."]
        );

        let time = Duration::from_secs(5 * 60 + 7);
        for (event, text) in [
            (
                Event::StillRunning(Who::A, true, time),
                "A: Roblox is still running: yes, for 5 minutes.",
            ),
            (
                Event::StillRunning(Who::B, false, time),
                "B: Roblox is still running: no, for 5 minutes.",
            ),
            (
                Event::Ended(Who::A, time),
                "A: Roblox ended after 5 min 7 s.",
            ),
            (
                Event::NotStarted(Who::A, StartError::TimedOut),
                "A: Roblox didn't open within 2 minutes. It may still open. \
                 Close it completely, also in the tray next to the clock, before the next try.",
            ),
        ] {
            assert_eq!(event.text(), text);
        }
    }

    /// What the events of this line say about the servers.
    fn same_server(windows: &mut Windows, who: Who, event: LogEvent) -> Option<bool> {
        let events = windows.heard(who, event, LeftHow::Left);
        events.iter().find_map(|event| match event {
            Event::SameServer(same) => Some(*same),
            _ => None,
        })
    }

    #[test]
    fn compares_the_servers_whoever_joins_last() {
        let mut windows = both_open();
        let mut join = |who: Who, id: &str| {
            let tried = same_server(&mut windows, who, joining(id, PLACE));
            assert_eq!(tried, None, "it is only on its way");
            same_server(&mut windows, who, LogEvent::Joined)
        };
        assert_eq!(join(Who::A, GAME_ID), None);
        assert_eq!(join(Who::B, &GAME_ID.to_uppercase()), Some(true));
        assert_eq!(join(Who::A, OTHER_GAME_ID), Some(false));
        assert_eq!(join(Who::B, OTHER_GAME_ID), Some(true));
    }

    #[test]
    fn a_failed_join_is_never_compared() {
        let mut windows = both_open();
        for (who, event) in [
            (Who::A, joining(GAME_ID, PLACE)),
            (Who::A, LogEvent::Joined),
            (Who::B, joining(GAME_ID, PLACE)),
            (Who::B, LogEvent::Left),
            // A joins again, and B's failed try doesn't count.
            (Who::A, joining(GAME_ID, PLACE)),
            (Who::A, LogEvent::Joined),
        ] {
            assert_eq!(same_server(&mut windows, who, event), None);
        }
        assert_eq!(windows.game_id(Who::B), None);
    }

    #[test]
    fn a_left_server_is_never_compared() {
        let mut windows = both_open();
        for (who, event) in [
            (Who::A, joining(GAME_ID, PLACE)),
            (Who::A, LogEvent::Joined),
            (Who::B, joining(GAME_ID, PLACE)),
            (Who::A, LogEvent::Left),
            (Who::B, LogEvent::Joined),
        ] {
            assert_eq!(same_server(&mut windows, who, event), None);
        }
        assert_eq!(windows.game_id(Who::A), None);
    }

    #[test]
    fn leaving_the_old_server_late_keeps_the_new_one() {
        let mut windows = both_open();
        for event in [
            joining(GAME_ID, PLACE),
            LogEvent::Joined,
            joining(OTHER_GAME_ID, PLACE),
            LogEvent::Left,
            LogEvent::Joined,
        ] {
            windows.heard(Who::A, event, LeftHow::Left);
        }
        assert_eq!(windows.game_id(Who::A).as_deref(), Some(OTHER_GAME_ID));
    }

    /// Runs `start_in_order`. Opening A takes 5 seconds and works unless
    /// `a_fails`, and A's game id is known `after` that. Returns what was opened after how
    /// many seconds, and the events.
    async fn order(
        place_id: Option<u64>,
        a_fails: Option<Opened>,
        after: Option<u64>,
    ) -> (Vec<(Who, Target, u64)>, Vec<Event>) {
        let begin = Instant::now();
        let (sender, windows) = watch::channel(Windows::default());
        let (opened, said) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let open = |who, target: Target| {
            opened
                .borrow_mut()
                .push((who, target, begin.elapsed().as_secs()));
            let sender = sender.clone();
            async move {
                sleep(Duration::from_secs(5)).await;
                if who == Who::A && a_fails.is_none() {
                    sender.send_modify(|windows| windows.slot_mut(who).pid = Some(1));
                    if let Some(after) = after {
                        tokio::spawn(async move {
                            sleep(Duration::from_secs(after)).await;
                            sender.send_modify(|windows| {
                                windows.heard(who, joining(GAME_ID, PLACE), LeftHow::Left);
                            });
                        });
                    }
                }
                match a_fails {
                    Some(failure) if who == Who::A => failure,
                    _ => Opened::At(Instant::now()),
                }
            }
        };
        start_in_order(place_id, windows, open, |event| {
            said.borrow_mut().push(event)
        })
        .await;
        (opened.into_inner(), said.into_inner())
    }

    fn target(place_id: Option<u64>, game_id: Option<&str>) -> Target {
        Target {
            place_id,
            game_id: game_id.map(str::to_string),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn b_follows_a_to_its_server() {
        let (opened, said) = order(Some(PLACE), None, Some(20)).await;
        assert_eq!(
            opened,
            [
                (Who::A, target(Some(PLACE), None), 0),
                (Who::B, target(Some(PLACE), Some(GAME_ID)), 25),
            ]
        );
        assert_eq!(said, []);
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_game_id_b_gets_the_place_only() {
        let (opened, said) = order(Some(PLACE), None, None).await;
        assert_eq!(
            opened,
            [
                (Who::A, target(Some(PLACE), None), 0),
                (Who::B, target(Some(PLACE), None), 65),
            ]
        );
        assert_eq!(said, [Event::NoGameId]);
    }

    #[tokio::test(start_paused = true)]
    async fn b_starts_without_waiting_if_there_is_nothing_to_wait_for() {
        let (opened, said) = order(Some(PLACE), Some(Opened::No), None).await;
        assert_eq!(opened[1], (Who::B, target(Some(PLACE), None), 5));
        assert_eq!(said, [Event::ANotRunning]);

        let (opened, said) = order(None, None, None).await;
        assert_eq!(opened[1], (Who::B, target(None, None), 5));
        assert_eq!(said, []);
    }

    #[tokio::test(start_paused = true)]
    async fn b_doesnt_start_while_a_may_still_open() {
        for place_id in [Some(PLACE), None] {
            let (opened, said) = order(place_id, Some(Opened::MaybeLater), None).await;
            assert_eq!(opened, [(Who::A, target(place_id, None), 0)]);
            assert_eq!(said, [Event::AMayOpenLater]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn saves_a_renewed_login_in_up_to_five_tries() {
        for (works_at, expected, tries) in [(1, true, 1), (5, true, 5), (6, false, 5)] {
            let tried = Cell::new(0);
            let save = || {
                tried.set(tried.get() + 1);
                match tried.get() >= works_at {
                    true => Ok(()),
                    false => Err(io::Error::other("in use")),
                }
            };
            assert_eq!(saved(save).await, expected);
            assert_eq!(tried.get(), tries);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn one_empty_process_list_is_no_end() {
        for (lists, expected) in [
            ([vec![], vec![7]], false),
            ([vec![7], vec![]], false),
            ([vec![], vec![8]], true),
        ] {
            let lists = RefCell::new(lists.into_iter());
            let running = || lists.borrow_mut().next().unwrap().into_iter().collect();
            assert_eq!(is_gone(7, running).await, expected);
        }
    }

    #[test]
    fn tells_leaving_from_disconnecting() {
        let start = "2026-12-23T12:11:25.367Z,1.267578,6c34,6";
        let log = format!(
            "{start} [FLog::CreatorOutput] leaveUGCGameInternal\r\n\
             {start} [FLog::Network] Time to disconnect replication data: 0.012\r\n\
             {start} [FLog::Network] serverId: 10.0.0.1|51536\r\n\
             {start} [FLog::SingleSurfaceApp] leaveUGCGameInternal\r\n"
        );
        assert_eq!(how_left(&log, 0), LeftHow::Disconnected);
        assert_eq!(how_left(&log, 1), LeftHow::Left);
        assert_eq!(how_left(&log, 2), LeftHow::Unclear);
    }

    #[test]
    fn the_file_keeps_earlier_runs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("proof").join("events.txt");
        for event in [Event::LockBusy, Event::LockHeld] {
            let mut events = Events::open(&path);
            events.add(event);
            // Read while it is still open: every event is written at once.
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.trim_end().ends_with(&event.text()), "{text}");
            assert_eq!(events.list.len(), 1);
        }
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("=====").count(), 4, "{text}");
        assert!(text.contains(&Event::LockBusy.text()), "{text}");
    }
}
