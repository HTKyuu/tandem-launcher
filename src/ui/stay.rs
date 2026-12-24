//! Lists whose rows come and go. A row that is gone is still seen for a moment
//! while it fades out.

use std::time::{Duration, Instant};

use super::motion::{Curve, Motion};

const COMING_MS: u64 = 240;
const LEAVING_MS: u64 = 130;
/// Between two that come in together, and after how many the rest comes at once.
const WAIT_MS: u64 = 40;
const MOST_WAITS: u64 = 7;

pub struct Stay<T> {
    all: Vec<Kept<T>>,
    /// Nothing comes in when the app has just started.
    is_first: bool,
}

pub struct Kept<T> {
    pub id: u64,
    pub item: T,
    comes: Option<Instant>,
    leaves: Option<Instant>,
}

/// How a row is drawn right now.
pub struct Shown {
    pub opacity: f32,
    pub down: f32,
    pub scale: f32,
}

impl<T> Default for Stay<T> {
    fn default() -> Stay<T> {
        Stay {
            all: Vec::new(),
            is_first: true,
        }
    }
}

impl<T> Stay<T> {
    /// These are all there are now, in this order. `at_once`: nothing fades.
    pub fn show(&mut self, items: Vec<(u64, T)>, now: Instant, at_once: bool) {
        let mut before = std::mem::take(&mut self.all);
        let mut fresh = 0;
        for (id, item) in items {
            let old = before
                .iter_mut()
                .find(|kept| kept.id == id && kept.leaves.is_none());
            let comes = match old {
                Some(kept) => {
                    // Marks it as one that stays.
                    kept.leaves = Some(now + Duration::from_secs(3600));
                    kept.comes
                }
                None if at_once || self.is_first => None,
                None => {
                    let wait = WAIT_MS * u64::min(fresh, MOST_WAITS);
                    fresh += 1;
                    Some(now + Duration::from_millis(wait))
                }
            };
            self.all.push(Kept {
                id,
                item,
                comes,
                leaves: None,
            });
        }
        self.is_first = false;
        // Those that go keep their place behind the one they were behind.
        let mut place = 0;
        for mut kept in before {
            if kept.leaves.is_some_and(|leaves| leaves > now) {
                let id = kept.id;
                let stays = |one: &Kept<T>| one.id == id && one.leaves.is_none();
                place = self.all.iter().position(stays).unwrap_or(place) + 1;
                continue;
            }
            if at_once {
                continue;
            }
            kept.leaves = kept.leaves.or(Some(now));
            self.all.insert(place, kept);
            place += 1;
        }
    }

    /// Drops those that can't be seen any more. Call it before drawing.
    pub fn sweep(&mut self, now: Instant) {
        self.all.retain(|kept| {
            let gone = kept.leaves.map(|at| now.saturating_duration_since(at));
            gone.is_none_or(|time| time < Duration::from_millis(LEAVING_MS))
        });
    }

    /// Also those on their way out.
    pub fn all(&self) -> &[Kept<T>] {
        &self.all
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
}

impl<T> Kept<T> {
    /// It can't be used any more.
    pub fn is_leaving(&self) -> bool {
        self.leaves.is_some()
    }

    pub fn shown(&self, motion: &mut Motion) -> Shown {
        let part = |since: Instant, ms: u64| {
            let gone = motion.now.saturating_duration_since(since);
            gone.as_secs_f32() * 1000. / ms as f32
        };
        let moves = if motion.reduced { 0. } else { 1. };
        if let Some(leaves) = self.leaves {
            let done = Curve::Out.at(part(leaves, LEAVING_MS));
            motion.go_on();
            return Shown {
                opacity: 1. - done,
                down: 0.,
                scale: 1. - 0.02 * done * moves,
            };
        }
        let time = self.comes.map_or(1., |comes| part(comes, COMING_MS));
        let done = Curve::Out.at(time);
        if time < 1. {
            motion.go_on();
        }
        Shown {
            opacity: done,
            down: 12. * (1. - done) * moves,
            scale: 1.,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(stay: &Stay<()>) -> Vec<(u64, bool)> {
        let all = stay.all().iter();
        all.map(|kept| (kept.id, kept.is_leaving())).collect()
    }

    fn show(stay: &mut Stay<()>, now: Instant, ids: &[u64]) {
        stay.show(ids.iter().map(|&id| (id, ())).collect(), now, false);
    }

    #[test]
    fn a_row_that_goes_keeps_its_place_until_it_is_gone() {
        let (mut stay, now) = (Stay::default(), Instant::now());
        show(&mut stay, now, &[1, 2, 3]);
        show(&mut stay, now, &[1, 3]);
        assert_eq!(ids(&stay), [(1, false), (2, true), (3, false)]);
        show(&mut stay, now, &[3, 1]);
        assert_eq!(ids(&stay), [(3, false), (1, false), (2, true)]);
        stay.sweep(now + Duration::from_millis(LEAVING_MS));
        assert_eq!(ids(&stay), [(3, false), (1, false)]);
    }

    #[test]
    fn a_row_that_comes_back_is_a_new_one() {
        let (mut stay, now) = (Stay::default(), Instant::now());
        show(&mut stay, now, &[1, 2]);
        show(&mut stay, now, &[2]);
        show(&mut stay, now, &[1, 2]);
        assert_eq!(ids(&stay), [(1, true), (1, false), (2, false)]);
    }

    #[test]
    fn at_first_nothing_moves_and_later_one_after_another() {
        let (mut stay, now) = (Stay::default(), Instant::now());
        show(&mut stay, now, &[1]);
        show(&mut stay, now, &[1, 2, 3]);
        let mut motion = Motion::default();
        motion.now = now + Duration::from_millis(60);
        let shown: Vec<f32> = stay
            .all()
            .iter()
            .map(|kept| kept.shown(&mut motion).opacity)
            .collect();
        assert_eq!(shown[0], 1.);
        assert!(shown[1] > shown[2] && shown[2] > 0.);
    }

    #[test]
    fn at_once_nothing_fades() {
        let (mut stay, now) = (Stay::default(), Instant::now());
        show(&mut stay, now, &[1, 2]);
        stay.show(vec![(2, ()), (3, ())], now, true);
        assert_eq!(ids(&stay), [(2, false), (3, false)]);
        let mut motion = Motion::default();
        assert_eq!(stay.all()[1].shown(&mut motion).opacity, 1.);
    }
}
