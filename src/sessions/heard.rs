//! What the log of a client means for its account, above all whether the account
//! fell out of its game.

use std::time::Duration;

use tokio::time::Instant;

use super::{Entry, GAME_ID_WITHIN, Phase, now_ms};
use crate::log_reader::LogEvent;

/// How long an account has to begin to join once its Roblox is open, and then
/// to arrive.
pub(super) const JOIN_WITHIN: Duration = Duration::from_secs(60);
/// How long a client is still open if its person closed the window.
const CLOSES_WITHIN: Duration = Duration::from_secs(5);
/// How long the lines about one move to another server can be apart. All that
/// were seen came within a second.
const MOVES_WITHIN: Duration = Duration::from_secs(5);

/// Roblox's code for a kick because nobody touched the account.
const IDLE_CODE: u32 = 278;
/// The client's own answer. It says nothing about why.
const CLIENT_CODE: u32 = 285;
/// Roblox's codes for a connection that broke, from its list of `ConnectionError`:
/// timeouts, errors while sending or receiving, and "connection lost". The code of
/// a kick by the game (267) or of a closed server (288) isn't here.
const LOST_CODES: [u32; 10] = [260, 261, 262, 266, 277, 279, 290, 296, 297, 298];
/// One of these is in a sentence about a lost connection, in English or German.
const LOST_WORDS: [&str; 2] = ["connection", "verbindung"];
/// When that kick comes, for ends without a code. Roblox does it after 20 minutes.
const IDLE_FROM: Duration = Duration::from_secs(19 * 60);
const IDLE_TO: Duration = Duration::from_secs(22 * 60);

/// What the log of one client said so far.
#[derive(Default)]
pub(super) struct Heard {
    /// The place and game id it went to last, unless it left there.
    server: Option<(u64, String)>,
    /// When a join has failed.
    join_until: Option<Instant>,
    lost: Option<Lost>,
    check: Check,
}

/// Whether the person was told about a check. Once is enough for a client.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Check {
    #[default]
    None,
    New,
    Told,
}

/// A connection that ended. That happens at every teleport too, so it counts only
/// if nothing else follows.
struct Lost {
    counts_at: Instant,
    code: Option<u32>,
    reason: Option<String>,
    /// Whether Roblox's sentence speaks of idling, if there is one.
    for_idling: Option<bool>,
    /// It ended when Roblox kicks hidden accounts for idling.
    in_idle_time: bool,
}

impl Lost {
    /// The code tells most surely, then the sentence, and the time only without
    /// both.
    fn is_idle(&self) -> bool {
        match self.code {
            Some(code) => code == IDLE_CODE,
            None => self.for_idling.unwrap_or(self.in_idle_time),
        }
    }

    /// Whether the connection broke, and nobody ended it. No log on the computer
    /// this was made on ever told why, so without a word it counts as broken.
    fn is_broken(&self) -> bool {
        match (self.code, self.for_idling) {
            (Some(code), _) => LOST_CODES.contains(&code),
            (None, None) => true,
            (None, Some(_)) => self.reason.as_ref().is_some_and(|reason| {
                let reason = reason.to_lowercase();
                LOST_WORDS.iter().any(|word| reason.contains(word))
            }),
        }
    }
}

impl Heard {
    /// Of a client that was just opened to go to a place, or only opened.
    pub fn opened(place_id: Option<u64>) -> Heard {
        Heard {
            join_until: place_id.map(|_| Instant::now() + JOIN_WITHIN),
            ..Heard::default()
        }
    }

    /// When to call `time_is_up`.
    pub fn time(&self) -> Option<Instant> {
        let lost = self.lost.as_ref().map(|lost| lost.counts_at);
        lost.or(self.join_until)
    }

    /// Scripts in a game could perhaps fake lines, so this only decides what is
    /// shown, which server others join and whether the account joins again. What
    /// comes while the launcher closes the client goes to `Entry::if_it_stays`.
    pub fn hear(&mut self, entry: &mut Entry, event: LogEvent) {
        let closing = entry.closing;
        if closing && entry.if_it_stays.is_none() {
            return;
        }
        // If its log says that it left. Then Roblox went back to its home page.
        let person_has_it = entry.tries.person_looked && !entry.running.hidden;
        let could_not_join = !closing && entry.did_not_get_in() && !person_has_it;
        let running = entry.if_it_stays.as_mut().unwrap_or(&mut entry.running);
        match event {
            // Anywhere else a person is at it already.
            LogEvent::CheckShown if running.phase.is_before_join() => {
                self.join_until = None;
                running.phase = Phase::Verifying;
                if self.check == Check::None && !closing {
                    self.check = Check::New;
                }
            }
            LogEvent::CheckSolved if running.phase == Phase::Verifying => {
                self.on_the_way();
                running.phase = Phase::Starting;
                // It joins only now, and others may wait for its server.
                entry.wait_until = Instant::now() + GAME_ID_WITHIN;
            }
            LogEvent::Account(_) | LogEvent::CheckShown | LogEvent::CheckSolved => {}
            LogEvent::Joining { game_id, place_id } => {
                self.on_the_way();
                running.phase = Phase::Joining;
                running.reason = None;
                running.place_id = Some(place_id);
                running.game_id = Some(game_id.clone());
                self.server = Some((place_id, game_id));
            }
            LogEvent::Joined => {
                (self.join_until, self.lost) = (None, None);
                entry.window.joined_at = Some(Instant::now());
                if !closing {
                    // It got in without another try.
                    entry.again = entry.again.filter(|again| !again.by_itself);
                }
                running.phase = Phase::InGame;
                running.since_ms = now_ms();
                running.reason = None;
                running.game_id = None;
                if let Some((place_id, game_id)) = self.server.clone() {
                    running.place_id = Some(place_id);
                    running.game_id = Some(game_id);
                }
            }
            LogEvent::Teleported if self.lost.is_some() => {
                // `Joining` tells where to, if it comes.
                self.on_the_way();
                running.phase = Phase::Joining;
                running.game_id = None;
            }
            LogEvent::Teleported => {}
            // Whoever leaves does it before the connection ends.
            LogEvent::Left if self.lost.is_some() => {}
            LogEvent::Left if matches!(running.phase, Phase::Kicked | Phase::Disconnected) => {}
            LogEvent::Left if could_not_join => {
                // Nobody can close a hidden window by hand. A visible one may just
                // be closing, and then its client ends before that.
                let wait = if running.hidden {
                    Duration::ZERO
                } else {
                    CLOSES_WITHIN
                };
                self.join_until = Some(Instant::now() + wait);
            }
            LogEvent::Left if closing => {
                // Because the launcher closes it, so its server is still wanted.
                if matches!(running.phase, Phase::InGame | Phase::Joining) {
                    (self.server, self.join_until) = (None, None);
                    running.phase = Phase::Disconnected;
                }
            }
            LogEvent::Left => {
                self.join_until = None;
                // While joining this can be a late line about the server before.
                // Then `Joined` still comes, and is about the new one.
                if running.phase == Phase::InGame {
                    self.server = None;
                }
                if running.phase != Phase::InApp {
                    running.since_ms = now_ms();
                }
                running.phase = Phase::InApp;
                running.game_id = None;
                if !running.hidden {
                    entry.stop_rejoining();
                }
            }
            // Just after joining it is about the server before.
            LogEvent::ClientDisconnect if joined_within(entry, MOVES_WITHIN) => {}
            LogEvent::ClientDisconnect | LogEvent::ConnectionEnded => {
                self.lose(entry);
            }
            LogEvent::Disconnected {
                code,
                reason,
                for_idling,
            } => {
                if let Some(lost) = self.lose(entry) {
                    let says_little = matches!(lost.code, None | Some(CLIENT_CODE));
                    if says_little || code == Some(IDLE_CODE) {
                        lost.code = code.or(lost.code);
                    }
                    lost.reason = lost.reason.take().or(reason);
                    lost.for_idling = lost.for_idling.max(for_idling);
                }
            }
        }
    }

    /// True once, if there is a check the person has to be told about.
    pub fn takes_check(&mut self) -> bool {
        let is_new = self.check == Check::New;
        if is_new {
            self.check = Check::Told;
        }
        is_new
    }

    fn on_the_way(&mut self) {
        self.lost = None;
        self.join_until = Some(Instant::now() + JOIN_WITHIN);
    }

    /// Several lines tell about the same end. None if it is about a server that it
    /// left already.
    fn lose(&mut self, entry: &Entry) -> Option<&mut Lost> {
        if entry.if_it_stays.as_ref().unwrap_or(&entry.running).phase != Phase::InGame {
            return None;
        }
        self.server = None;
        Some(self.lost.get_or_insert_with(|| Lost {
            counts_at: Instant::now() + MOVES_WITHIN,
            code: None,
            reason: None,
            for_idling: None,
            in_idle_time: !entry.closing && is_idle_time(entry),
        }))
    }

    /// The connection is lost for good, or a join took too long.
    pub fn time_is_up(&mut self, entry: &mut Entry) {
        let lost = self.lost.take();
        self.join_until = None;
        if entry.closing && entry.if_it_stays.is_none() {
            return;
        }
        let running = entry.if_it_stays.as_mut().unwrap_or(&mut entry.running);
        let Some(lost) = lost else {
            running.phase = Phase::Failed;
            return;
        };
        let is_idle = lost.is_idle();
        entry.connection_broke = !is_idle && lost.is_broken();
        running.phase = if is_idle {
            Phase::Kicked
        } else {
            Phase::Disconnected
        };
        running.reason = lost.reason;
    }

    /// Its client is gone, so nothing can follow anymore.
    pub fn client_ended(&mut self, entry: &mut Entry) {
        if self.lost.is_some() {
            self.time_is_up(entry);
        }
    }
}

fn joined_within(entry: &Entry, time: Duration) -> bool {
    let joined_at = entry.window.joined_at;
    joined_at.is_some_and(|at| at.elapsed() < time)
}

/// Whether it was hidden and in the game for as long as Roblox allows. A person
/// may have touched one that was shown.
fn is_idle_time(entry: &Entry) -> bool {
    let since = entry.window.joined_at.max(Some(entry.touched_at));
    let idle = since.map(|at| at.elapsed());
    entry.running.hidden && idle.is_some_and(|idle| (IDLE_FROM..=IDLE_TO).contains(&idle))
}
