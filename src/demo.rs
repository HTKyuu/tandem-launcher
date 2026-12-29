//! Stands in for Roblox, to look at the window without any account:
//!
//!     cargo run --features demo --example demo -- "t=light&s=plain&tab=games&n=10"
//!
//! opens it, and with a folder in front pictures of any number of them are saved
//! there instead, without a window that anybody sees. On Linux that needs a screen
//! with X11, like the one of `xvfb-run`:
//!
//!     … --example demo -- pictures "home:home=usual" "menu:n=3&menu"
//!
//!   t=dark|light   theme, without it the system's
//!   s=plain|tone   style
//!   clear=…        transparency, 0 without it
//!   tab=…          home, games, friends, avatar, automation, performance or
//!                  settings
//!   dev            developer mode
//!   streamer       streamer mode
//!   n=…            number of accounts, 5 without it
//!   expired        the second account has to log in again
//!   sel=1,2        the selected accounts, the third and fourth without it
//!   running=1,2    accounts that are running
//!   home=…         what Home shows: usual, states, unheard, out, mixed, many or
//!                  long. With n= above 12, many has as many as that
//!   heavy=1,2      accounts that need too much memory
//!   stuck          a Roblox that is closed stays open
//!   windows=…      which Roblox windows are hidden: hideAll, onlyMain or showAll
//!   place=…        the last place ID, that of the first game without it
//!   closed         the accounts are folded in
//!   busy, busy=ms  Roblox was open before, with a number only that long
//!   long           the first account and the first game have a long name
//!   games=…        number of saved games, 3 without it
//!   servers=…      number of private servers of the first game, 2 without it
//!   server=…       the last private server
//!   noblur         "Transparency effects" is off in Windows
//!   runtime        as on Linux, with two programs that Roblox runs in, or with all or
//!                  none
//!   ask            the system still has to allow keys, pictures and graphics
//!   potato         potato graphics are on
//!   nostart        Start with Windows can't be switched
//!   fixed          another order of the accounts can't be saved
//!   late=…         milliseconds until an order is saved
//!   notice=…       shows this notice
//!   auto           there are some automations
//!   presets        there are some presets for avatars
//!   pictures=…     a folder with pictures of the free items, like a607702162.png
//!   noitems        the free items can't be loaded
//!   unseen         no account has a shown window, so there is no preview
//!   login          the login window stays open
//!   size=900x580   size of the window
//!   do=…           what a person does then, one after another: click:x,y
//!                  right:x,y down:x,y move:x,y up:x,y scroll:x,y,lines key:tab
//!                  type:text wait:ms shot:name for a picture in between, and quit,
//!                  which only Linux asks about in the window

mod items;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, OperatingSystem, Pixels, PlatformInput, Point, QuitMode,
    ScrollDelta, ScrollEvent, WindowHandle, point, px, size,
};
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};
use tokio::time::sleep;

use crate::app::snapshot::{RunningAccount, SavedSettings, Snapshot};
use crate::app::usage::{Details, Load, Usage, WindowSize};
use crate::app::{Answer, Backend, Event};
use crate::avatars::{Dressing, Item, Progress as Dressed};
use crate::friends::{Friending, Progress as Befriended};
use crate::link::{ServerLink, parse_place, parse_server};
use crate::log_view::{Kind, LogLine, LogPart, Progress};
use crate::model::automation::{Automation, Every, INSIDE, Key, Spot, Step};
use crate::model::preset::{ItemId, Preset};
use crate::model::{Account, Game, Server, Settings, Style, Theme, Windows};
use crate::pace::Problem;
use crate::platform::{HAS_MENU_BAR, LockState, Permission, Picture, RuntimeState};
use crate::sessions::Phase;
use crate::sessions::automations;
use crate::ui::{self, Root};
use crate::window::options;

const SYSTEM: OperatingSystem = match HAS_MENU_BAR {
    true => OperatingSystem::Mac,
    false => OperatingSystem::Windows,
};
const NAMES: [&str; 12] = [
    "NovaBuilds",
    "TestPilot01",
    "TestPilot02",
    "QA_Mika",
    "BuilderBee",
    "StudioFox",
    "LagTester",
    "MapWalker",
    "ShopTest",
    "LowRobux",
    "GuestSeven",
    "MobileMia",
];
const HARBOR: u64 = 4820173365;
const SKY: u64 = 7719204418;
const DUNGEON: u64 = 9130582277;
const UNSAVED: u64 = 1234567890;
const LONG: &str =
    "Harbor Tycoon Winter Update with Double Coins and New Boats [BETA] for Testers Only";
const MB: u64 = 1024 * 1024;

/// What was asked for, like the query of an address.
#[derive(Clone, Default)]
struct Query(HashMap<String, String>);

impl Query {
    fn new(text: &str) -> Query {
        let pairs = text.split('&').filter(|pair| !pair.is_empty()).map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (name.to_owned(), value.replace("%20", " "))
        });
        Query(pairs.collect())
    }

    fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn number(&self, name: &str) -> Option<u64> {
        self.get(name)?.parse().ok()
    }

    fn ids(&self, name: &str, otherwise: &str) -> Vec<u64> {
        let ids = self.get(name).unwrap_or(otherwise).split(',');
        ids.filter_map(|id| id.parse().ok()).collect()
    }
}

struct Befriending {
    user_ids: Vec<u64>,
    began: Instant,
    is_stopped: bool,
}

struct Wearing {
    user_ids: Vec<u64>,
    items: usize,
    began: Instant,
    is_stopped: bool,
}

struct Fake {
    query: Query,
    began: Instant,
    state: Mutex<Snapshot>,
    befriending: Mutex<Option<Befriending>>,
    wearing: Mutex<Option<Wearing>>,
    events: mpsc::UnboundedSender<Event>,
}

/// The backend that only pretends.
struct Demo {
    runtime: Runtime,
    fake: Arc<Fake>,
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.expect("it is later than 1970").as_millis() as u64
}

fn presets() -> Vec<Preset> {
    let presets = [
        (
            "Street",
            vec![
                ItemId::Asset(451221329),
                ItemId::Asset(7192553841),
                ItemId::Asset(6984763785),
                ItemId::Bundle(896),
            ],
        ),
        (
            "Cozy",
            vec![
                ItemId::Asset(1103003368),
                ItemId::Asset(6984765766),
                ItemId::Asset(8721985925),
                ItemId::Bundle(894),
            ],
        ),
        (
            "Winter",
            vec![
                ItemId::Asset(9243992729),
                ItemId::Asset(376527115),
                ItemId::Asset(6984740059),
                ItemId::Bundle(872),
            ],
        ),
        (
            "Pink",
            vec![
                ItemId::Asset(451220849),
                ItemId::Bundle(949),
                ItemId::Asset(9240776381),
                ItemId::Bundle(905),
            ],
        ),
    ];
    let preset = |(id, (name, items)): (u64, (&str, _))| Preset {
        id,
        name: name.to_owned(),
        items,
    };
    (1..).zip(presets).map(preset).collect()
}

fn account(i: usize, query: &Query) -> Account {
    let is_long = i == 0 && query.has("long");
    let name = NAMES[i % NAMES.len()];
    let (name, display_name) = match is_long {
        true => (
            "nova_builds_twice_01".to_owned(),
            "Nova Builds Everything Twice",
        ),
        false => (name.to_lowercase(), name),
    };
    Account {
        user_id: i as u64 + 1,
        name,
        display_name: display_name.to_owned(),
        avatar_url: None,
        needs_login: i == 1 && query.has("expired"),
    }
}

fn game(place_id: u64, name: impl Into<String>) -> Game {
    Game {
        place_id,
        universe_id: place_id,
        name: name.into(),
        icon_url: None,
        servers: Vec::new(),
    }
}

fn private_server(id: u64, name: impl Into<String>, place_id: u64) -> Server {
    Server {
        id,
        name: name.into(),
        place_id,
        link_code: id.to_string(),
    }
}

fn server(number: u64) -> Option<String> {
    Some(format!("c3f1a7e2-91d4-4b0e-8a57-{number:012}"))
}

impl Fake {
    fn new(query: Query, events: mpsc::UnboundedSender<Event>) -> Fake {
        let accounts = 0..query.number("n").unwrap_or(5) as usize;
        let names = [
            (HARBOR, "Harbor Tycoon"),
            (SKY, "Sky Obby"),
            (DUNGEON, "Dungeon Draft"),
        ];
        let games = query.number("games").unwrap_or(3);
        let games = (0..games).map(|i| match names.get(i as usize) {
            Some((place_id, name)) => game(*place_id, *name),
            None => game(
                1000000000 + i * 7654321,
                format!("{} {i}", names[i as usize % 3].1),
            ),
        });
        let settings = Settings {
            theme: match query.get("t") {
                Some("dark") => Theme::Dark,
                Some("light") => Theme::Light,
                _ => Theme::System,
            },
            style: match query.get("s") {
                Some("plain") => Style::Plain,
                _ => Style::Tone,
            },
            same_server: true,
            players_open: !query.has("closed"),
            selected: query.ids("sel", "3,4"),
            last_place: match query.get("place") {
                Some(place) => place.parse().ok(),
                None => Some(HARBOR),
            },
            last_server: query.number("server"),
            windows: match query.get("windows") {
                Some("onlyMain") => Windows::OnlyMain,
                Some("showAll") => Windows::ShowAll,
                _ => Windows::HideAll,
            },
            transparency: query.number("clear").unwrap_or(0) as u8,
            potato_graphics: query.has("potato"),
            streamer_mode: query.has("streamer"),
            developer_mode: query.has("dev"),
            ram_limit: Some(150),
            automations: match query.has("auto") {
                true => some_automations(),
                false => Vec::new(),
            },
            presets: match query.has("presets") {
                true => presets(),
                false => Vec::new(),
            },
            ..Settings::default()
        };
        let mut state = Snapshot {
            accounts: accounts.map(|i| account(i, &query)).collect(),
            games: games.collect(),
            settings,
            revision: 1,
            autostart: false,
            windows_transparency: !query.has("noblur"),
            missing: match query.has("ask") {
                true => vec![Permission::Input, Permission::Pictures, Permission::Flags],
                false => Vec::new(),
            },
            runtime: query.has("runtime").then_some(RuntimeState {
                name: Some("Nightcap"),
                hint: Some(match query.get("runtime") {
                    Some("none") => "Install Sober, Cordial, Nightcap or Mocktail first.",
                    Some("all") => "Every account gets a Sober of its own.",
                    _ => "Every account logs in once in the Nightcap window.",
                }),
                only_one: None,
                installed: match query.get("runtime") {
                    Some("all") => [false, true, true, true, true],
                    Some("none") => Default::default(),
                    _ => [false, false, false, true, true],
                },
            }),
            lock: if query.has("busy") {
                LockState::Busy
            } else {
                LockState::Held
            },
            running: Vec::new(),
            automations: Vec::new(),
        };
        if let Some(first) = state.games.first_mut() {
            let names = ["Farming", "Trading with friends"];
            let servers = (0..query.number("servers").unwrap_or(2)).map(|i| {
                let name = match names.get(i as usize) {
                    Some(name) => (*name).to_owned(),
                    None => format!("Server {}", i + 1),
                };
                private_server(i + 1, name, first.place_id)
            });
            first.servers = servers.collect();
            if query.has("long") {
                first.name = LONG.to_owned();
                if let Some(server) = first.servers.first_mut() {
                    server.name = LONG.to_owned();
                }
            }
        }
        let started = query.ids("running", "").into_iter();
        let started: Vec<_> = started
            .map(|id| running(&state, id, Some(HARBOR)))
            .collect();
        let scene = scene(&state, query.get("home").unwrap_or_default());
        state.running = started.into_iter().chain(scene).collect();
        state.automations = progress(&state.settings.automations);
        Fake {
            query,
            began: Instant::now(),
            state: Mutex::new(state),
            befriending: Mutex::new(None),
            wearing: Mutex::new(None),
            events,
        }
    }

    fn state(&self) -> MutexGuard<'_, Snapshot> {
        self.state.lock().expect("no thread has panicked")
    }

    fn send(&self) {
        let state = self.state().clone();
        let _ = self.events.send(Event::State(Box::new(state)));
    }

    fn change(&self, change: impl FnOnce(&mut Snapshot)) {
        let mut state = self.state();
        change(&mut state);
        state.automations = progress(&state.settings.automations);
        state.revision += 1;
        drop(state);
        self.send();
    }

    fn change_one(&self, user_id: u64, change: impl FnOnce(&mut RunningAccount)) {
        let one = |state: &mut Snapshot| {
            if let Some(one) = state.running.iter_mut().find(|one| one.user_id == user_id) {
                change(one);
            }
        };
        self.change(one);
    }

    fn notice(&self, text: impl Into<String>) {
        let _ = self.events.send(Event::Notice(text.into()));
    }

    fn name_of(&self, user_id: u64) -> String {
        let state = self.state();
        let account = state.accounts.iter().find(|one| one.user_id == user_id);
        account.map_or(String::new(), |account| account.display_name.clone())
    }

    /// Like the real ones, one after another.
    async fn open(self: Arc<Self>, users: Vec<u64>, game_id: Option<String>) {
        let game_id = game_id.or_else(|| server(now_ms() % 1_000_000_000_000));
        for user_id in users {
            sleep(Duration::from_millis(900)).await;
            self.change_one(user_id, |one| one.since_ms = now_ms());
            let (fake, game_id) = (self.clone(), game_id.clone());
            tokio::spawn(async move {
                sleep(Duration::from_millis(400)).await;
                fake.change_one(user_id, |one| {
                    one.phase = Phase::Joining;
                    one.game_id = game_id;
                });
                sleep(Duration::from_millis(1200)).await;
                fake.change_one(user_id, |one| one.phase = Phase::InGame);
            });
        }
    }
}

fn running(state: &Snapshot, user_id: u64, place_id: Option<u64>) -> RunningAccount {
    let main = state.accounts.first().map(|account| account.user_id);
    let game = state
        .games
        .iter()
        .find(|game| Some(game.place_id) == place_id);
    RunningAccount {
        user_id,
        place_id,
        game_id: None,
        game_name: game.map(|game| game.name.clone()),
        phase: Phase::Starting,
        message: None,
        since_ms: now_ms(),
        hidden: match state.settings.windows {
            Windows::HideAll => true,
            Windows::OnlyMain => Some(user_id) != main,
            Windows::ShowAll => false,
        },
    }
}

fn scene(state: &Snapshot, name: &str) -> Vec<RunningAccount> {
    use Phase::*;
    // An account that has been running for some seconds.
    let since = |user_id: u64, seconds: u64, place_id, phase, game_id: Option<String>| {
        let mut one = running(state, user_id, place_id);
        one.since_ms -= seconds * 1000;
        one.phase = phase;
        let name = NAMES[(user_id as usize - 1) % NAMES.len()];
        one.message = (phase == Failed).then(|| match game_id {
            None => format!("{name} hasn't joined yet. Check its Roblox window."),
            Some(_) => format!("{name} couldn't join the game."),
        });
        one.game_id = game_id;
        one
    };
    let kicked = |mut one: RunningAccount| {
        one.message = Some("You were kicked by the game".to_owned());
        one
    };
    let shown = |mut one: RunningAccount| {
        one.hidden = false;
        one
    };
    let (harbor, sky) = (Some(HARBOR), Some(SKY));
    match name {
        "usual" => vec![
            since(1, 724, harbor, InGame, server(1)),
            since(2, 718, harbor, InGame, server(1)),
            since(5, 6, sky, Joining, server(2)),
        ],
        "states" => vec![
            since(1, 3723, harbor, InGame, server(1)),
            since(2, 700, harbor, Failed, server(1)),
            since(3, 95, sky, Failed, server(2)),
            since(4, 60, sky, InApp, None),
            since(5, 6, Some(UNSAVED), Joining, server(3)),
            since(6, 2, None, Starting, None),
        ],
        "unheard" => vec![
            since(1, 724, harbor, InGame, server(1)),
            since(2, 90, harbor, Failed, None),
            since(3, 95, sky, Failed, server(2)),
            since(4, 130, harbor, Verifying, None),
        ],
        "out" => vec![
            since(1, 1450, harbor, InGame, server(1)),
            since(2, 1440, harbor, Kicked, server(1)),
            kicked(since(3, 1430, harbor, Disconnected, server(1))),
            since(4, 1300, sky, Kicked, server(2)),
            since(5, 1290, sky, Disconnected, server(2)),
        ],
        "mixed" => vec![
            shown(since(1, 1450, harbor, InGame, server(1))),
            since(2, 1442, harbor, InGame, server(1)),
            since(3, 1430, harbor, Kicked, server(1)),
            kicked(since(4, 1425, harbor, Disconnected, server(1))),
            since(5, 8, harbor, Joining, server(1)),
            since(6, 2, sky, Starting, None),
        ],
        "many" => (0..state.accounts.len().max(12) as u64)
            .map(|i| {
                let place = [HARBOR, SKY, DUNGEON, HARBOR][i as usize % 4];
                let seconds = 4000_u64.saturating_sub(i * 73).max(60);
                since(i + 1, seconds, Some(place), InGame, server(i % 4))
            })
            .collect(),
        "long" => {
            let mut all = vec![
                since(1, 43_200, harbor, InGame, server(1)),
                since(2, 718, harbor, Joining, server(1)),
                since(3, 95, harbor, Failed, server(2)),
            ];
            for one in &mut all {
                one.game_name = Some(LONG.to_owned());
            }
            all
        }
        _ => Vec::new(),
    }
}

fn some_automations() -> Vec<Automation> {
    let one = |id: u64, name: &str, every, steps: &[Step], users: &[u64]| Automation {
        id,
        name: name.to_owned(),
        on_since: (id != 3).then_some(id),
        every,
        steps: steps.to_vec(),
        users: users.to_vec(),
    };
    let click = |x, y| Step::Click(Some(Spot { x, y }));
    let coins = [
        Step::Key(Key::LeftThenRight),
        Step::Wait(2),
        click(664, 559),
    ];
    let chest = [click(120, 300), Step::Wait(5), click(400, 315)];
    vec![
        one(1, "Claim coins", Every::Ten, &coins, &[1, 2, 3]),
        one(
            2,
            "Stay active",
            Every::Five,
            &[Step::Key(Key::Space)],
            &[5, 6],
        ),
        one(3, "Daily chest", Every::Ten, &chest, &[4, 7]),
    ]
}

/// The first one didn't work for the third account.
fn progress(automations: &[Automation]) -> Vec<automations::Progress> {
    let on = automations.iter().filter(|one| one.on_since.is_some());
    on.map(|one| automations::Progress {
        id: one.id,
        next_ms: Some(now_ms() + if one.id == 1 { 252_000 } else { 100_000 }),
        is_running: false,
        failed: match one.id {
            1 => vec![3],
            _ => Vec::new(),
        },
    })
    .collect()
}

/// Sky, grass and a button.
fn a_game() -> Picture {
    let (width, height) = (u32::from(INSIDE.0), u32::from(INSIDE.1));
    let pixel = |at: u32| {
        let (x, y) = (at % width, at / width);
        let is_button = (570..760).contains(&x) && (525..592).contains(&y);
        match (is_button, y) {
            (true, _) => [0xe9, 0xe5, 0xe1, 0xff],
            (_, ..340) => [0x98, 0x8c, 0x80, 0xff],
            _ => [0x5a, 0x64, 0x5a, 0xff],
        }
    };
    Picture {
        width,
        height,
        bgra: (0..width * height).flat_map(pixel).collect(),
    }
}

/// Goes up and down a little. A hidden one needs much less, like the real one.
fn usage(one: &RunningAccount) -> Usage {
    let wave = 1. + 0.2 * (now_ms() as f64 / 5000. + one.user_id as f64).sin();
    let (cpu, ram, gpu, vram) = match one.hidden {
        true => (1.2, 270., 0., 7),
        false => (4.2, 1100., 13. * wave, 420),
    };
    Usage {
        user_id: one.user_id,
        cpu: cpu * wave,
        ram: (ram * wave * MB as f64) as u64,
        reserved: 1450 * MB,
        gpu: Some(gpu),
        vram: Some(vram * MB),
    }
}

/// Everything once, and then a print every 3 seconds.
fn logs(from: Option<Progress>, everything: bool, began: Instant) -> LogPart {
    let at = began.elapsed().as_secs() / 3;
    let mut progress = Progress::default();
    progress.at = at;
    let line = |ago: u64, kind, text: &str| LogLine {
        time: Some(utc(now_ms() / 1000 - ago)),
        kind,
        text: text.to_owned(),
    };
    if let Some(from) = from {
        let (kind, start) = if everything {
            (Kind::Other, "[Output] ")
        } else {
            (Kind::Print, "")
        };
        let new = (from.at < at).then(|| line(0, kind, &format!("{start}Wave {at} started")));
        return LogPart {
            progress,
            fresh: false,
            lines: new.into_iter().collect(),
        };
    }
    let more = |text: &str| LogLine {
        time: None,
        ..line(0, Kind::Error, text)
    };
    let queue = "DataStore request was added to queue. If request queue fills, further requests will be dropped.";
    let lines = match everything {
        true => (0..200)
            .map(|i| {
                line(
                    200 - i,
                    Kind::Other,
                    &format!("[Graphics] Vulkan frame {i} presented"),
                )
            })
            .collect(),
        false => vec![
            line(724, Kind::Event, "Joining Harbor Tycoon"),
            line(719, Kind::Event, "Joined Harbor Tycoon"),
            line(718, Kind::Print, "Loading data for the account"),
            line(716, Kind::Print, "Data loaded in 0.42 s"),
            line(690, Kind::Warning, queue),
            line(
                402,
                Kind::Error,
                "ServerScriptService.Shop.Handler:41: attempt to index nil with 'Price'",
            ),
            more("Stack Begin"),
            more("Script 'ServerScriptService.Shop.Handler', Line 41 - function buy"),
            more("Stack End"),
            line(120, Kind::Event, "Kicked for idling"),
            line(96, Kind::Event, "Joining Harbor Tycoon"),
            line(91, Kind::Event, "Joined Harbor Tycoon"),
            line(60, Kind::Print, "Wave 12 started"),
        ],
    };
    LogPart {
        progress,
        fresh: true,
        lines,
    }
}

/// Always on the same day, because nobody sees it.
fn utc(seconds: u64) -> String {
    let (hour, minute, second) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    format!("2026-12-24T{hour:02}:{minute:02}:{second:02}.000Z")
}

impl Demo {
    fn new(query: Query, events: mpsc::UnboundedSender<Event>) -> Demo {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("Windows has threads left");
        let fake = Arc::new(Fake::new(query, events));
        fake.send();
        if let Some(text) = fake.query.get("notice") {
            fake.notice(text);
        }
        if let Some(ms) = fake.query.number("busy") {
            let fake = fake.clone();
            runtime.spawn(async move {
                sleep(Duration::from_millis(ms)).await;
                fake.change(|state| state.lock = LockState::Held);
            });
        }
        Demo { runtime, fake }
    }

    fn answer<T, F>(&self, work: impl FnOnce(Arc<Fake>) -> F) -> Answer<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let (sender, answer) = oneshot::channel();
        let work = work(self.fake.clone());
        self.runtime.spawn(async move { sender.send(work.await) });
        answer
    }
}

impl Backend for Demo {
    fn add_account(&self) -> Answer<()> {
        self.answer(|fake| async move {
            let seconds = if fake.query.has("login") {
                1_000_000
            } else {
                2
            };
            sleep(Duration::from_secs(seconds)).await;
            fake.change(|state| {
                let new = account(state.accounts.len(), &fake.query);
                state.accounts.push(new);
            });
        })
    }

    fn remove_account(&self, user_id: u64) {
        if self
            .fake
            .state()
            .running
            .iter()
            .any(|one| one.user_id == user_id)
        {
            let name = self.fake.name_of(user_id);
            return self.fake.notice(format!("Close {name} first."));
        }
        self.fake.change(|state| {
            state.accounts.retain(|account| account.user_id != user_id);
            state.settings.selected.retain(|id| *id != user_id);
            for automation in &mut state.settings.automations {
                automation.users.retain(|id| *id != user_id);
            }
        });
    }

    fn order_accounts(&self, user_ids: Vec<u64>) -> Answer<Option<Snapshot>> {
        self.answer(|fake| async move {
            sleep(Duration::from_millis(
                fake.query.number("late").unwrap_or(0),
            ))
            .await;
            if fake.query.has("fixed") {
                fake.notice("Couldn't save your changes.");
                return Some(fake.state().clone());
            }
            fake.change(|state| {
                let place =
                    |account: &Account| user_ids.iter().position(|id| *id == account.user_id);
                state
                    .accounts
                    .sort_by_key(|account| place(account).unwrap_or(user_ids.len()));
            });
            Some(fake.state().clone())
        })
    }

    /// Finds every game but 404.
    fn add_game(&self, text: String) -> Answer<bool> {
        self.answer(|fake| async move {
            let Ok(Some(place_id)) = parse_place(&text) else {
                fake.notice("That's not a place ID or game link.");
                return false;
            };
            sleep(Duration::from_millis(900)).await;
            if place_id == 404 {
                fake.notice("This game doesn't exist.");
                return false;
            }
            fake.change(|state| {
                if state.games.iter().all(|game| game.place_id != place_id) {
                    state.games.push(game(place_id, format!("Game {place_id}")));
                }
            });
            true
        })
    }

    fn remove_game(&self, place_id: u64) {
        self.fake
            .change(|state| state.games.retain(|game| game.place_id != place_id));
    }

    /// Every shared link leads to this game.
    fn add_server(&self, place_id: u64, name: String, link: String) -> Answer<bool> {
        self.answer(|fake| async move {
            let its_place = match parse_server(&link) {
                Some(ServerLink::Known { place_id, .. }) => place_id,
                Some(ServerLink::Shared(_)) => place_id,
                None => {
                    fake.notice("That's not a private server link.");
                    return false;
                }
            };
            sleep(Duration::from_millis(900)).await;
            if its_place != place_id {
                fake.notice("This private server belongs to another game.");
                return false;
            }
            fake.change(|state| {
                let mut games = state.games.iter_mut();
                if let Some(game) = games.find(|game| game.place_id == place_id) {
                    let id = game.servers.last().map_or(1, |last| last.id + 1);
                    let name = match name.trim() {
                        "" => format!("Server {id}"),
                        name => name.to_owned(),
                    };
                    game.servers.push(private_server(id, name, place_id));
                }
            });
            true
        })
    }

    fn remove_server(&self, place_id: u64, server_id: u64) {
        self.fake.change(|state| {
            let mut games = state.games.iter_mut();
            if let Some(game) = games.find(|game| game.place_id == place_id) {
                game.servers.retain(|server| server.id != server_id);
            }
        });
    }

    fn save_settings(&self, settings: Settings) -> Answer<SavedSettings> {
        self.answer(|fake| async move {
            fake.change(|state| {
                state.settings = Settings {
                    last_place: state.settings.last_place,
                    last_server: state.settings.last_server,
                    ..settings
                };
            });
            let state = fake.state();
            SavedSettings {
                settings: state.settings.clone(),
                revision: state.revision,
            }
        })
    }

    fn set_autostart(&self, on: bool) -> Answer<()> {
        self.answer(|fake| async move {
            match fake.query.has("nostart") {
                true => fake.notice("Couldn't save your changes."),
                false => fake.state().autostart = on,
            }
            fake.send();
        })
    }

    fn play(&self, user_ids: Vec<u64>, place_id: u64, server_id: Option<u64>) -> Answer<bool> {
        self.answer(|fake| async move {
            let mut started = Vec::new();
            for user_id in user_ids {
                let is_open = fake
                    .state()
                    .running
                    .iter()
                    .any(|one| one.user_id == user_id);
                match is_open {
                    true => fake.notice(format!("{} is already running.", fake.name_of(user_id))),
                    false => started.push(user_id),
                }
            }
            fake.change(|state| {
                state.settings.last_place = Some(place_id);
                state.settings.last_server = server_id;
                let new = started.iter().map(|id| running(state, *id, Some(place_id)));
                let new: Vec<_> = new.collect();
                state.running.extend(new);
            });
            tokio::spawn(fake.clone().open(started, None));
            true
        })
    }

    fn close_running(&self, user_id: u64) -> Answer<()> {
        self.answer(|fake| async move {
            sleep(Duration::from_millis(900)).await;
            if !fake.query.has("stuck") {
                fake.change(|state| state.running.retain(|one| one.user_id != user_id));
            }
        })
    }

    fn rejoin(&self, user_ids: Vec<u64>, same_server: bool) {
        let fake = self.fake.clone();
        self.runtime.spawn(async move {
            for user_id in user_ids {
                let mut game_id = None;
                fake.change_one(user_id, |one| {
                    one.phase = Phase::Starting;
                    one.message = None;
                    game_id = one.game_id.take().filter(|_| same_server);
                });
                sleep(Duration::from_millis(900)).await;
                fake.clone().open(vec![user_id], game_id).await;
            }
        });
    }

    fn set_hidden(&self, user_ids: Vec<u64>, hidden: bool) {
        self.fake.change(|state| {
            for one in &mut state.running {
                if user_ids.contains(&one.user_id) {
                    one.hidden = hidden;
                }
            }
        });
    }

    fn make_friends(&self, user_ids: Vec<u64>) -> Answer<bool> {
        self.answer(|fake| async move {
            *fake.befriending.lock().expect("no thread has panicked") = Some(Befriending {
                user_ids,
                began: Instant::now(),
                is_stopped: false,
            });
            tokio::spawn(async move {
                sleep(Duration::from_secs(2)).await;
                fake.notice("Roblox is slowing TestPilot01 down. Retrying in 15s.");
            });
            true
        })
    }

    fn stop_friends(&self) {
        let mut befriending = self
            .fake
            .befriending
            .lock()
            .expect("no thread has panicked");
        if let Some(befriending) = &mut *befriending {
            befriending.is_stopped = true;
        }
    }

    /// Everybody gets a friend per second, and the second account is slowed down.
    fn friending(&self) -> Friending {
        let befriending = self
            .fake
            .befriending
            .lock()
            .expect("no thread has panicked");
        let Some(befriending) = &*befriending else {
            return Friending::default();
        };
        let others = befriending.user_ids.len() - 1;
        let seconds = befriending.began.elapsed().as_secs_f32();
        let progress = |(i, user_id): (usize, &u64)| {
            let waits = i == 1 && seconds > 2. && seconds < 17.;
            let left = ((17. - seconds) * 1000.) as u64;
            Befriended {
                user_id: *user_id,
                friends: others.min(if waits { 1 } else { seconds as usize }),
                others,
                wait_ms: (waits && !befriending.is_stopped).then_some(left),
                problem: None,
            }
        };
        let accounts: Vec<_> = befriending
            .user_ids
            .iter()
            .enumerate()
            .map(progress)
            .collect();
        let is_done = accounts.iter().all(|one| one.friends == others);
        Friending {
            running: !befriending.is_stopped && !is_done,
            accounts,
        }
    }

    fn free_items(&self) -> Answer<Option<Arc<[Item]>>> {
        self.answer(|fake| async move {
            sleep(Duration::from_millis(300)).await;
            (!fake.query.has("noitems")).then(|| items::items().into())
        })
    }

    fn wear(&self, user_ids: Vec<u64>, items: Vec<ItemId>, _: bool) -> Answer<bool> {
        self.answer(|fake| async move {
            sleep(Duration::from_millis(300)).await;
            *fake.wearing.lock().expect("no thread has panicked") = Some(Wearing {
                user_ids,
                items: items.len(),
                began: Instant::now(),
                is_stopped: false,
            });
            true
        })
    }

    fn stop_wearing(&self) {
        let mut wearing = self.fake.wearing.lock().expect("no thread has panicked");
        if let Some(wearing) = &mut *wearing {
            wearing.is_stopped = true;
        }
    }

    /// Everybody gets an item per second, and the second account needs a human check.
    fn dressing(&self) -> Dressing {
        let wearing = self.fake.wearing.lock().expect("no thread has panicked");
        let Some(wearing) = &*wearing else {
            return Dressing::default();
        };
        let seconds = wearing.began.elapsed().as_secs() as usize;
        let progress = |(i, user_id): (usize, &u64)| {
            let is_checked = i == 1 && seconds > 1;
            Dressed {
                user_id: *user_id,
                items: seconds.min(if i == 1 { 1 } else { wearing.items }),
                all: wearing.items,
                is_done: is_checked || seconds > wearing.items,
                has_changed: !is_checked && seconds > wearing.items,
                wait_ms: None,
                problem: is_checked.then_some(Problem::HumanCheck),
            }
        };
        let accounts = wearing.user_ids.iter().enumerate();
        let accounts: Vec<_> = accounts.map(progress).collect();
        Dressing {
            running: !wearing.is_stopped && !accounts.iter().all(|one| one.is_done),
            accounts,
        }
    }

    /// With room for 15 accounts.
    fn load(&self) -> Answer<Option<Load>> {
        self.answer(|fake| async move {
            let state = fake.state();
            let open = state
                .running
                .iter()
                .filter(|one| one.phase != Phase::Starting);
            let mut accounts: Vec<Usage> = open.map(usage).collect();
            let heavy = fake.query.ids("heavy", "");
            for one in &mut accounts {
                if heavy.contains(&one.user_id) {
                    one.reserved = 3170 * MB;
                }
            }
            Some(Load {
                total_cpu: accounts.iter().map(|usage| usage.cpu).sum(),
                total_ram: accounts.iter().map(|usage| usage.ram).sum(),
                room_for: 15_u64.saturating_sub(accounts.len() as u64),
                accounts,
            })
        })
    }

    fn details(&self, user_id: u64) -> Answer<Option<Details>> {
        self.answer(|_| async move {
            Some(Details {
                pid: 10_000 + user_id as u32 * 4,
                window: Some(WindowSize {
                    width: 816,
                    height: 638,
                }),
            })
        })
    }

    fn logs(&self, _: u64, from: Option<Progress>, everything: bool) -> Answer<Option<LogPart>> {
        self.answer(|fake| async move { Some(logs(from, everything, fake.began)) })
    }

    fn preview(&self, user_ids: Vec<u64>) -> Answer<Option<(u64, Picture)>> {
        self.answer(|fake| async move {
            let first = *user_ids.first()?;
            (!fake.query.has("unseen")).then(|| (first, a_game()))
        })
    }

    fn end_preview(&self) {}

    fn ask_for(&self, permission: Permission) {
        let change = |state: &mut Snapshot| state.missing.retain(|one| *one != permission);
        self.fake.change(change);
    }

    fn picture(&self, url: String) -> Answer<Option<Vec<u8>>> {
        self.answer(|fake| async move {
            let folder = fake.query.get("pictures")?;
            let file = format!("{}.png", url.rsplit('/').next()?);
            std::fs::read(PathBuf::from(folder).join(file)).ok()
        })
    }

    fn check_again(&self) {}

    fn closes_to_tray(&self) -> bool {
        false
    }

    fn running(&self) -> usize {
        self.fake.state().running.len()
    }

    fn quit(&self) -> bool {
        self.fake.events.send(Event::End).is_ok()
    }

    fn end(&self) {}
}

/// Opens the window, or saves pictures.
pub fn run() {
    let mut words = std::env::args().skip(1);
    let first = words.next().unwrap_or_default();
    let shots: Vec<String> = words.collect();
    if shots.is_empty() {
        let (sender, events) = mpsc::unbounded_channel();
        let demo = Demo::new(Query::new(&first), sender);
        crate::window::run(Arc::new(demo), events);
        return;
    }
    let folder = PathBuf::from(first);
    gpui_platform::application().run(move |cx| {
        ui::prepare(cx);
        cx.set_quit_mode(QuitMode::Explicit);
        cx.spawn(async move |cx| {
            for shot in shots {
                let (name, query) = shot.split_once(':').unwrap_or((&shot, ""));
                show(&folder, name, Query::new(query), cx).await;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

async fn show(folder: &std::path::Path, name: &str, query: Query, cx: &mut AsyncApp) {
    let (sender, mut events) = mpsc::unbounded_channel();
    let demo = Arc::new(Demo::new(query.clone(), sender));
    let asked = demo.clone();
    let opening = cx.update(|cx| {
        // Linux only draws what is on a screen, and that can be one nobody sees.
        let options = options(cfg!(target_os = "linux"), cx);
        cx.open_window(options, |window, cx| {
            cx.new(|cx| Root::new(demo, window, cx))
        })
    });
    let window = opening.await.expect("a window can be opened");
    let (wide, high) = query
        .get("size")
        .and_then(|size| size.split_once('x'))
        .unwrap_or(("900", "580"));
    let area = size(px(wide.parse().unwrap()), px(high.parse().unwrap()));
    window
        .update(cx, |_, window, _| window.resize(area))
        .expect("it is open");
    let hearing = cx.spawn(async move |cx| {
        while let Some(event) = events.recv().await {
            let heard = window.update(cx, |root, window, cx| root.hear(event, window, cx));
            if heard.is_err() {
                return;
            }
        }
    });
    // Nobody asks a window for pictures that can't be seen.
    let any: AnyWindowHandle = window.into();
    let drawing = cx.spawn(async move |cx| {
        // There it is on a screen, and one that was drawn already isn't shown again.
        while !cfg!(target_os = "linux") {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let drawn = any.update(cx, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            });
            if drawn.is_err() {
                return;
            }
        }
    });
    let executor = cx.background_executor().clone();
    let wait = |ms: u64| executor.timer(Duration::from_millis(ms));
    wait(300).await;
    let tab = query.get("tab").unwrap_or_default().to_owned();
    let opened = window.update(cx, |root, window, cx| {
        // Nobody sees it, but here it counts.
        root.seen(true, cx);
        root.show_tab(&tab, window, cx);
    });
    opened.expect("it is open");
    wait(700).await;
    for step in query
        .get("do")
        .unwrap_or_default()
        .split(';')
        .filter(|step| !step.is_empty())
    {
        let (what, how) = step.split_once(':').unwrap_or((step, ""));
        match what {
            "wait" => wait(how.parse().unwrap()).await,
            // As in the tray.
            "quit" => {
                let backend: Arc<dyn Backend> = asked.clone();
                cx.update(|cx| crate::window::ask_and_quit(window, backend, cx));
            }
            "shot" => save(&window, &folder.join(format!("{name}-{how}.png")), cx),
            _ => person(&window, what, how, cx),
        }
    }
    save(&window, &folder.join(format!("{name}.png")), cx);
    drop((hearing, drawing));
    let _ = window.update(cx, |_, window, _| window.remove_window());
}

fn save(window: &WindowHandle<Root>, path: &std::path::Path, cx: &mut AsyncApp) {
    #[cfg(not(target_os = "linux"))]
    let draw = |window: &gpui::Window| window.render_to_image().ok();
    #[cfg(target_os = "linux")]
    let draw = crate::platform::shell::window::picture;
    let picture = window.update(cx, |_, window, _| draw(window));
    let picture = picture.expect("it is open").expect("it can be drawn");
    picture.save(path).expect("the folder is there");
}

/// What a person does with the mouse and the keys.
fn person(window: &WindowHandle<Root>, what: &str, how: &str, cx: &mut AsyncApp) {
    let numbers: Vec<f32> = how
        .split(',')
        .filter_map(|number| number.parse().ok())
        .collect();
    let position = point(
        px(numbers.first().copied().unwrap_or(0.)),
        px(numbers.get(1).copied().unwrap_or(0.)),
    );
    let events = match what {
        "click" => press(position, MouseButton::Left),
        "right" => press(position, MouseButton::Right),
        "down" => press(position, MouseButton::Left)[..2].to_vec(),
        "move" => vec![moving(position, None)],
        "drag" => vec![moving(position, Some(MouseButton::Left))],
        "up" => press(position, MouseButton::Left)[2..].to_vec(),
        "scroll" => vec![PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Lines(point(0., numbers.get(2).copied().unwrap_or(-3.))),
            ..Default::default()
        })],
        "key" => vec![],
        "type" => vec![],
        _ => panic!("nobody can do {what}"),
    };
    let act = |cx: &mut App| {
        let any = (*window).into();
        cx.update_window(any, |_, window, cx| {
            for event in events {
                window.dispatch_event(event, cx);
            }
            if what == "key" {
                window.dispatch_keystroke(key(how), cx);
            }
            if what == "type" {
                for letter in how.chars() {
                    let mut stroke = key(&letter.to_lowercase().to_string());
                    stroke.key_char = Some(letter.to_string());
                    window.dispatch_keystroke(stroke, cx);
                }
            }
        })
    };
    cx.update(act).expect("it is open");
}

fn key(name: &str) -> Keystroke {
    match Keystroke::parse_with_os(name, SYSTEM) {
        Ok(key) => key,
        Err(_) => panic!("{name} is no key"),
    }
}

fn moving(position: Point<Pixels>, pressed_button: Option<MouseButton>) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button,
        modifiers: Modifiers::default(),
    })
}

fn press(position: Point<Pixels>, button: MouseButton) -> Vec<PlatformInput> {
    vec![
        moving(position, None),
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    ]
}
