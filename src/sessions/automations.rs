//! Automations: whose turn it is, and when. Each account's window is visited on its
//! own, never two at once, because there is only one mouse and one keyboard.
//!
//! While one account waits between two presses, the others go on. Or a long wait
//! would hold them all up, maybe until Roblox kicks them.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::time::{Instant, timeout_at};

use super::{Entry, Inner, Phase, Sessions, Starter, locked, now_ms};
use crate::model::automation::{Automation, Step, owner};
use crate::platform::Press;

/// How an automation goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub id: u64,
    /// Unix time in milliseconds. None while it runs, or if it does nothing.
    pub next_ms: Option<u64>,
    pub is_running: bool,
    /// The accounts in whose window the last press didn't work.
    pub failed: Vec<u64>,
}

#[derive(Default)]
pub(super) struct Automations {
    /// What the person has set.
    wanted: Vec<Automation>,
    /// Those that are on.
    on: Vec<On>,
}

struct On {
    id: u64,
    since: u64,
    /// When its last run was over, on both clocks.
    ended: Option<(Instant, u64)>,
    /// What is still to do in this run. Empty between two.
    turns: Vec<Turn>,
    failed: BTreeSet<u64>,
}

/// One visit to one account, and what comes after it.
struct Turn {
    user_id: u64,
    due: Instant,
    parts: std::vec::IntoIter<Part>,
}

/// What is pressed in one go.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    after: Duration,
    presses: Vec<Press>,
}

enum Next {
    Visit {
        automation: u64,
        user_id: u64,
        run: u64,
        handle: u64,
        presses: Vec<Press>,
    },
    /// Nothing until then, or until something changes.
    Wait(Option<Instant>),
}

fn every(automation: &Automation) -> Duration {
    Duration::from_secs(60 * u64::from(u32::from(automation.every)))
}

/// Split where it waits. A click without a spot does nothing, and neither does a wait
/// at the end.
fn parts(steps: &[Step]) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut part = Part {
        after: Duration::ZERO,
        presses: Vec::new(),
    };
    for step in steps {
        match step {
            Step::Key(key) => part.presses.push(Press::Key(*key)),
            Step::Click(Some(spot)) => part.presses.push(Press::Click(*spot)),
            Step::Click(None) => {}
            Step::Wait(seconds) => {
                let wait = Duration::from_secs((*seconds).into());
                if part.presses.is_empty() {
                    part.after += wait;
                } else {
                    let after = wait;
                    let presses = Vec::new();
                    parts.push(std::mem::replace(&mut part, Part { after, presses }));
                }
            }
        }
    }
    if !part.presses.is_empty() {
        parts.push(part);
    }
    parts
}

impl Entry {
    /// In a game, and not on its way out of it.
    fn can_be_visited(&self) -> Option<u64> {
        let stays = !self.closing && !self.updating && self.again.is_none();
        self.handle
            .filter(|_| stays && self.running.phase == Phase::InGame)
    }
}

impl Automations {
    fn set(&mut self, wanted: Vec<Automation>) {
        let before = std::mem::replace(&mut self.wanted, wanted);
        let wanted = &self.wanted;
        let steps_of = |all: &[Automation], id| {
            let one = all.iter().find(|one| one.id == id);
            one.map(|one| one.steps.clone())
        };
        let since = |id| wanted.iter().find(|one| one.id == id)?.on_since;
        // One that was switched off and on again begins anew.
        self.on.retain(|on| since(on.id) == Some(on.since));
        for one in wanted {
            if let Some(since) = one.on_since
                && !self.on.iter().any(|on| on.id == one.id)
            {
                self.on.push(On {
                    id: one.id,
                    since,
                    ended: None,
                    turns: Vec::new(),
                    failed: BTreeSet::new(),
                });
            }
        }
        for on in &mut self.on {
            let is_still_there = |user_id: &u64| owns(wanted, on.id, *user_id);
            on.failed.retain(is_still_there);
            on.turns.retain(|turn| is_still_there(&turn.user_id));
            // Nobody wants the old steps anymore. The new ones come next time.
            if !on.turns.is_empty() && steps_of(&before, on.id) != steps_of(wanted, on.id) {
                on.turns.clear();
                on.ended = Some((Instant::now(), now_ms()));
            }
        }
    }

    /// Begins those that are due. Returns when the next one is.
    fn begin(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        for on in &mut self.on {
            let Some(automation) = self.wanted.iter().find(|one| one.id == on.id) else {
                continue;
            };
            if !on.turns.is_empty() || !automation.does_something() {
                continue;
            }
            let parts = parts(&automation.steps);
            let due = on.ended.map_or(now, |(at, _)| at + every(automation));
            if due > now {
                next = Some(next.map_or(due, |next| next.min(due)));
                continue;
            }
            let users = automation.users.iter().copied();
            let own = users.filter(|&user_id| owns(&self.wanted, on.id, user_id));
            on.turns = own
                .map(|user_id| Turn {
                    user_id,
                    due: now + parts[0].after,
                    parts: parts.clone().into_iter(),
                })
                .collect();
            // If others have all of its accounts, there is nothing to do.
            on.ended = Some((now, now_ms()));
            if on.turns.is_empty() {
                let due = now + every(automation);
                next = Some(next.map_or(due, |next| next.min(due)));
            }
        }
        next
    }

    fn progress(&self) -> Vec<Progress> {
        let progress = |on: &On| {
            let automation = self.wanted.iter().find(|one| one.id == on.id)?;
            let is_running = !on.turns.is_empty();
            let next = on
                .ended
                .map(|(_, at)| at + every(automation).as_millis() as u64);
            Some(Progress {
                id: on.id,
                next_ms: next.filter(|_| !is_running && automation.does_something()),
                is_running,
                failed: on.failed.iter().copied().collect(),
            })
        };
        self.on.iter().filter_map(progress).collect()
    }
}

fn owns(wanted: &[Automation], id: u64, user_id: u64) -> bool {
    owner(wanted, user_id).is_some_and(|one| one.id == id)
}

impl<S: Starter + 'static> Sessions<S> {
    /// What is to be done from now on.
    pub fn set_automations(&self, wanted: Vec<Automation>) {
        {
            let mut automations = locked(&self.inner.automations);
            if automations.wanted == wanted {
                return;
            }
            automations.set(wanted);
        }
        self.inner.change(|_| {});
    }

    /// Of those that are on.
    pub fn automations(&self) -> Vec<Progress> {
        locked(&self.inner.automations).progress()
    }

    /// Sees to them. Never ends.
    pub fn watch_automations(&self) -> impl Future<Output = ()> + Send + 'static {
        let inner = self.inner.clone();
        async move {
            let mut changes = inner.changes.subscribe();
            loop {
                changes.mark_unchanged();
                match inner.next_visit() {
                    Next::Visit {
                        automation,
                        user_id,
                        run,
                        handle,
                        presses,
                    } => {
                        let worked = inner.visit(run, handle, presses).await;
                        inner.visited(automation, user_id, worked);
                    }
                    Next::Wait(Some(until)) => {
                        let _ = timeout_at(until, changes.changed()).await;
                    }
                    Next::Wait(None) => {
                        let _ = changes.changed().await;
                    }
                }
            }
        }
    }
}

impl<S: Starter + 'static> Inner<S> {
    fn next_visit(&self) -> Next {
        if self.quits.load(Ordering::SeqCst) {
            return Next::Wait(None);
        }
        let now = Instant::now();
        let mut automations = locked(&self.automations);
        let before = automations.progress();
        let begins = automations.begin(now);
        let visit = automations.next_turn(now, &self.entries());
        let is_same = automations.progress() == before;
        drop(automations);
        if !is_same {
            self.change(|_| {});
        }
        match visit {
            Ok(visit) => visit,
            Err(turn) => Next::Wait(begins.into_iter().chain(turn).min()),
        }
    }

    /// Nobody else touches its window meanwhile.
    async fn visit(&self, run: u64, handle: u64, presses: Vec<Press>) -> bool {
        {
            // What it is just told has to be over first.
            let _acting = self.acting.lock().await;
            self.update(run, |entry| entry.visited = true);
        }
        let worked = self.starter.visit(handle, presses).await;
        self.update(run, |entry| {
            entry.visited = false;
            if worked {
                entry.touched_at = Instant::now();
            }
            // It had its full power, and maybe didn't hide again.
            entry.window.ram_limit = None;
            entry.window.one_core = Some(false);
            (entry.window.visible, entry.window.told_at) = (None, None);
        });
        worked
    }

    fn visited(&self, automation: u64, user_id: u64, worked: bool) {
        // One that was just closed didn't fail.
        let is_there = self
            .entries()
            .iter()
            .any(|entry| entry.running.user_id == user_id && entry.can_be_visited().is_some());
        let mut automations = locked(&self.automations);
        if let Some(on) = automations.on.iter_mut().find(|on| on.id == automation) {
            if worked {
                on.failed.remove(&user_id);
            } else if is_there {
                on.failed.insert(user_id);
            }
            on.go_on(user_id, worked);
        }
        drop(automations);
        self.change(|_| {});
    }
}

impl On {
    /// This account's next part, or none if one didn't work: the rest wouldn't fit
    /// anymore.
    fn go_on(&mut self, user_id: u64, worked: bool) {
        let now = Instant::now();
        let Some(at) = self.turns.iter().position(|turn| turn.user_id == user_id) else {
            return;
        };
        let turn = &mut self.turns[at];
        match turn.parts.as_slice().first() {
            Some(part) if worked => turn.due = now + part.after,
            _ => _ = self.turns.remove(at),
        }
        // From the end of the run on.
        self.ended = Some((now, now_ms()));
    }
}

impl Automations {
    /// The one that is due the longest, or else when one is.
    fn next_turn(&mut self, now: Instant, entries: &[Entry]) -> Result<Next, Option<Instant>> {
        loop {
            let turns = self.on.iter().enumerate().flat_map(|(on, one)| {
                let turns = one.turns.iter().enumerate();
                turns.map(move |(at, turn)| (turn.due, on, at))
            });
            let (due, on, at) = turns.min().ok_or(None)?;
            if due > now {
                return Err(Some(due));
            }
            let on = &mut self.on[on];
            let user_id = on.turns[at].user_id;
            let entry = entries.iter().find_map(|entry| {
                let is_own = entry.running.user_id == user_id;
                Some((entry.run, entry.can_be_visited().filter(|_| is_own)?))
            });
            let part = on.turns[at].parts.next();
            let (Some((run, handle)), Some(part)) = (entry, part) else {
                // It isn't in a game now, so whatever failed is over.
                on.turns.remove(at);
                on.failed.remove(&user_id);
                on.ended = Some((now, now_ms()));
                continue;
            };
            return Ok(Next::Visit {
                automation: on.id,
                user_id,
                run,
                handle,
                presses: part.presses,
            });
        }
    }
}
