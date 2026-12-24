//! The accounts Windows reserves too much memory for. Only a restart gives it back.

use std::collections::{HashMap, HashSet};

use super::groups::has_time;
use crate::app::snapshot::RunningAccount;
use crate::app::usage::Load;

/// While it joins, and for a moment after that, an account needs more.
const SETTLES_WITHIN_MS: u64 = 60_000;

#[derive(Default)]
pub struct Heavy {
    /// In bytes, by user id.
    reserved: HashMap<u64, u64>,
    /// Those that were told to restart, but it isn't their turn yet.
    told: HashSet<u64>,
}

/// Whether what it needs now is what it needs, and it can be restarted.
fn counts(one: &RunningAccount, now_ms: u64) -> bool {
    let time = now_ms.saturating_sub(one.since_ms);
    has_time(one) && one.place_id.is_some() && time >= SETTLES_WITHIN_MS
}

impl Heavy {
    /// `limit` in bytes. It goes up and down a little all the time, so who is over
    /// it has to get clearly below it again.
    pub fn take(&mut self, load: &Load, limit: u64, running: &[RunningAccount], now_ms: u64) {
        let before = std::mem::take(&mut self.reserved);
        let is_too_much = |id: &u64, reserved: u64| {
            reserved >= limit || before.contains_key(id) && reserved >= limit / 10 * 9
        };
        let all = load.accounts.iter().map(|one| (one.user_id, one.reserved));
        self.reserved = all.filter(|(id, bytes)| is_too_much(id, *bytes)).collect();
        self.sweep(running, now_ms);
    }

    /// Forgets those that are gone or restart.
    pub fn sweep(&mut self, running: &[RunningAccount], now_ms: u64) {
        self.reserved.retain(|id, _| {
            let one = running.iter().find(|one| one.user_id == *id);
            one.is_some_and(|one| counts(one, now_ms))
        });
        self.told.retain(|id| self.reserved.contains_key(id));
    }

    /// None if it isn't too much.
    pub fn of(&self, user_id: u64) -> Option<u64> {
        self.reserved.get(&user_id).copied()
    }

    /// Those that nobody told to restart yet, in the order they are in.
    pub fn left(&self, running: &[RunningAccount]) -> Vec<u64> {
        let ids = running.iter().map(|one| one.user_id);
        ids.filter(|id| self.reserved.contains_key(id) && !self.told.contains(id))
            .collect()
    }

    pub fn told(&mut self, users: &[u64]) {
        self.told.extend(users);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::usage::Usage;
    use crate::sessions::Phase;

    const LIMIT: u64 = 2000;
    const NOW: u64 = 100_000;

    fn one(user_id: u64, phase: Phase) -> RunningAccount {
        RunningAccount {
            user_id,
            place_id: Some(1818),
            game_id: Some("a".to_owned()),
            game_name: None,
            phase,
            message: None,
            since_ms: 0,
            hidden: true,
        }
    }

    fn load(reserved: &[(u64, u64)]) -> Load {
        let usage = |&(user_id, reserved): &(u64, u64)| Usage {
            user_id,
            cpu: 1.,
            ram: 100,
            reserved,
            gpu: None,
            vram: None,
        };
        Load {
            accounts: reserved.iter().map(usage).collect(),
            total_cpu: 1.,
            total_ram: 100,
            room_for: 5,
        }
    }

    #[test]
    fn it_begins_at_the_limit_and_ends_clearly_below() {
        let running = [one(1, Phase::InGame), one(2, Phase::InGame)];
        let mut heavy = Heavy::default();
        let mut take = |first, second| {
            heavy.take(&load(&[(1, first), (2, second)]), LIMIT, &running, NOW);
            heavy.left(&running)
        };
        assert!(take(1999, 500).is_empty());
        assert_eq!(take(2000, 1800), [1]);
        assert_eq!(take(1800, 2500), [1, 2]);
        assert_eq!(take(1799, 1999), [2]);
        assert!(take(1900, 100).is_empty());
    }

    #[test]
    fn only_those_that_are_in_a_game_for_a_while_count() {
        let fresh = RunningAccount {
            since_ms: NOW - 59_999,
            ..one(1, Phase::InGame)
        };
        let nowhere = RunningAccount {
            place_id: None,
            ..one(2, Phase::InApp)
        };
        let running = [
            fresh,
            nowhere,
            one(3, Phase::Joining),
            one(4, Phase::Kicked),
            one(5, Phase::InGame),
        ];
        let all = [1, 2, 3, 4, 5, 6].map(|id| (id, 9000));
        let mut heavy = Heavy::default();
        heavy.take(&load(&all), LIMIT, &running, NOW);
        assert_eq!(heavy.left(&running), [5]);
        assert_eq!((heavy.of(5), heavy.of(4)), (Some(9000), None));
    }

    #[test]
    fn who_was_told_to_restart_is_told_once_but_still_marked() {
        let mut running = [one(1, Phase::InGame), one(2, Phase::InGame)];
        let mut heavy = Heavy::default();
        let both = load(&[(1, 3000), (2, 3000)]);
        heavy.take(&both, LIMIT, &running, NOW);
        heavy.told(&[1, 2]);
        heavy.take(&both, LIMIT, &running, NOW);
        assert!(heavy.left(&running).is_empty());
        assert_eq!(heavy.of(1), Some(3000));

        running[0].phase = Phase::Starting;
        heavy.sweep(&running, NOW);
        assert_eq!((heavy.of(1), heavy.of(2)), (None, Some(3000)));
        // Its Roblox didn't close, so it is still the old one.
        running[0].phase = Phase::InGame;
        heavy.take(&both, LIMIT, &running, NOW);
        assert_eq!(heavy.left(&running), [1]);
    }
}
