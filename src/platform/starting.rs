//! Finding the client that a start brought, among those that were there before.

use std::time::Duration;

use tokio::time::{Instant, sleep};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    NotInstalled,
    TimedOut,
}

pub(super) struct Waits {
    pub(super) every: Duration,
    /// How long a new process has to live to count. Some end right away.
    pub(super) alive: Duration,
    pub(super) limit: Duration,
}

pub(super) const START_WAITS: Waits = Waits {
    every: Duration::from_millis(250),
    alive: Duration::from_secs(2),
    limit: Duration::from_secs(120),
};

/// A client that was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Client {
    pub pid: u32,
    /// The program that was started is the client itself, and didn't start another
    /// one for it.
    pub is_direct: bool,
}

/// The new process there is after `open`, and what that gave. Every process
/// from before counts as old, also one that an earlier start gave up on.
pub(super) async fn new_after<T>(
    list: impl Fn() -> Option<Vec<u32>>,
    open: impl Future<Output = Option<T>>,
) -> Result<(u32, T), StartError> {
    // Without this list an open client would be taken for the new one.
    let old = first_list(&list, START_WAITS).await?;
    let opened = open.await.ok_or(StartError::NotInstalled)?;
    let pid = wait_for_new(old, list, START_WAITS).await?;
    Ok((pid, opened))
}

/// The processes there are before the start.
pub(super) async fn first_list(
    list: impl Fn() -> Option<Vec<u32>>,
    waits: Waits,
) -> Result<Vec<u32>, StartError> {
    let started = Instant::now();
    loop {
        if let Some(old) = list() {
            return Ok(old);
        }
        if started.elapsed() >= waits.limit {
            return Err(StartError::TimedOut);
        }
        sleep(waits.every).await;
    }
}

/// Waits for a process that isn't in `old`. Of several it takes the newest one
/// that stays alive.
pub(super) async fn wait_for_new(
    mut old: Vec<u32>,
    list: impl Fn() -> Option<Vec<u32>>,
    waits: Waits,
) -> Result<u32, StartError> {
    let started = Instant::now();
    // The newest one is last.
    let mut new: Vec<(u32, Instant)> = Vec::new();
    loop {
        let in_time = started.elapsed() < waits.limit;
        if let Some(running) = list() {
            // The system may give the id of an ended process to a new one.
            old.retain(|pid| running.contains(pid));
            new.retain(|(pid, _)| running.contains(pid));
            for pid in running {
                let known = old.contains(&pid) || new.iter().any(|(other, _)| *other == pid);
                if in_time && !known {
                    new.push((pid, Instant::now()));
                }
            }
            if let Some((pid, seen)) = new.last()
                && seen.elapsed() >= waits.alive
            {
                return Ok(*pid);
            }
        }
        // One that came just in time still gets the chance to stay alive, but
        // the list may fail from now on.
        let hard_end = waits.limit + 2 * waits.alive;
        if !in_time && new.is_empty() || started.elapsed() >= hard_end {
            return Err(StartError::TimedOut);
        }
        sleep(waits.every).await;
    }
}
