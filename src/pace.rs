//! How fast accounts may ask Roblox for something. The pace begins fast. From the
//! first "too many requests" on the account waits, twice as long after each further
//! one.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, sleep};

/// Between two requests of the same account, until Roblox complains.
pub const GAP: Duration = Duration::from_secs(1);
/// Between any two requests, or 50 accounts would send as many at once.
pub const SPACING: Duration = Duration::from_millis(200);
/// After the first "too many requests".
const FIRST_WAIT: Duration = Duration::from_secs(15);
const LONGEST_WAIT: Duration = Duration::from_secs(300);
/// Roblox may ask for more than that, but not for any time.
const LONGEST_ASKED: Duration = Duration::from_secs(900);
/// An account gives up when it was too many so often in a row.
const MOST_LIMITS: u32 = 6;
/// A connection can fail for a moment. All give up when it did for one account so
/// often in a row.
const MOST_LOST: u32 = 3;
const LOST_WAIT: Duration = Duration::from_secs(5);

/// Why an account doesn't go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    LoginExpired,
    HumanCheck,
    Limited,
}

/// How fast an account may go on.
pub struct Pace {
    gap: Duration,
    /// How often it was too many in a row.
    limits: u32,
    /// How often there was no connection in a row.
    lost: u32,
    /// Not before that.
    pub next: Instant,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            gap: GAP,
            limits: 0,
            lost: 0,
            next: Instant::now(),
        }
    }
}

impl Pace {
    pub fn went(&mut self) {
        self.limits = 0;
        self.lost = 0;
        self.next = Instant::now() + self.gap;
    }

    /// `asked` is what Roblox says. None if it should give up.
    pub fn was_too_fast(&mut self, asked: Option<Duration>) -> Option<Duration> {
        self.lost = 0;
        self.limits += 1;
        if self.limits >= MOST_LIMITS {
            return None;
        }
        let longer = if self.gap < FIRST_WAIT {
            FIRST_WAIT
        } else {
            (self.gap * 2).min(LONGEST_WAIT)
        };
        // What Roblox asks for counts only once.
        let wait = asked.map_or(longer, |asked| asked.min(LONGEST_ASKED).max(longer));
        self.gap = longer;
        self.next = Instant::now() + wait;
        Some(wait)
    }

    /// False if it should give up.
    pub fn lost_connection(&mut self) -> bool {
        self.lost += 1;
        self.next = Instant::now() + self.gap.max(LOST_WAIT);
        self.lost < MOST_LOST
    }
}

/// What all accounts that work at the same time stand in.
#[derive(Default)]
pub struct Line {
    is_stopped: watch::Sender<bool>,
    spacing: tokio::sync::Mutex<()>,
    /// When the last notices about too many requests came: with many accounts there
    /// would be far too many. The window shows all of it.
    told: Mutex<Vec<Instant>>,
}

impl Line {
    /// False if it was stopped already.
    pub fn stop(&self) -> bool {
        !self.is_stopped.send_replace(true)
    }

    pub fn is_stopped(&self) -> bool {
        *self.is_stopped.borrow()
    }

    /// Returns once it is stopped.
    pub async fn stopped(&self) {
        let mut is_stopped = self.is_stopped.subscribe();
        // The sender lives as long as this.
        let _ = is_stopped.wait_for(|is_stopped| *is_stopped).await;
    }

    /// Waits in line for the next request. False if it is stopped meanwhile.
    pub async fn keep_apart(&self) -> bool {
        let turn = async {
            let _one_at_a_time = self.spacing.lock().await;
            sleep(SPACING).await;
        };
        tokio::select! {
            biased;
            () = self.stopped() => false,
            () = turn => true,
        }
    }

    /// Whether there is room for one more notice about too many requests.
    pub fn may_tell(&self) -> bool {
        /// So long the window shows a notice, and so many at once.
        const SEEN: Duration = Duration::from_secs(5);
        const AT_ONCE: usize = 3;
        let now = Instant::now();
        let mut told = locked(&self.told);
        told.retain(|&told| now < told + SEEN);
        let has_room = told.len() < AT_ONCE;
        if has_room {
            told.push(now);
        }
        has_room
    }
}

pub fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
