//! Everything that moves. A value that is on its way somewhere can be sent
//! elsewhere at any moment, and turns around from where it is.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// What something is called: the number tells those of a kind apart.
pub type Key = (&'static str, u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// For what comes, goes or follows a press.
    Out,
    /// For panels at the edge.
    Drawer,
}

impl Curve {
    fn points(self) -> [f32; 4] {
        match self {
            Curve::Out => [0.23, 1., 0.32, 1.],
            Curve::Drawer => [0.32, 0.72, 0., 1.],
        }
    }

    /// How far the way is done when so much of the time is over, both from 0 to 1.
    pub fn at(self, time: f32) -> f32 {
        if time <= 0. {
            return 0.;
        }
        if time >= 1. {
            return 1.;
        }
        let [x1, y1, x2, y2] = self.points();
        let bezier = |a: f32, b: f32, t: f32| {
            let rest = 1. - t;
            3. * rest * rest * t * a + 3. * rest * t * t * b + t * t * t
        };
        let (mut low, mut high) = (0., 1.);
        for _ in 0..24 {
            let middle = (low + high) / 2.;
            if bezier(x1, x2, middle) < time {
                low = middle;
            } else {
                high = middle;
            }
        }
        bezier(y1, y2, (low + high) / 2.)
    }
}

/// How something moves.
#[derive(Clone, Copy, Debug)]
pub struct Move {
    pub ms: u64,
    pub curve: Curve,
    pub wait_ms: u64,
    /// Whether it also moves after a key was pressed. Otherwise it is there at
    /// once: with keys nobody wants to wait.
    pub with_keys: bool,
    /// Whether it is only a fade, which stays with reduced motion.
    pub is_fade: bool,
}

pub const fn out(ms: u64) -> Move {
    Move {
        ms,
        curve: Curve::Out,
        wait_ms: 0,
        with_keys: false,
        is_fade: false,
    }
}

pub const fn fade(ms: u64) -> Move {
    Move {
        is_fade: true,
        ..out(ms)
    }
}

impl Move {
    pub const fn drawer(self) -> Move {
        Move {
            curve: Curve::Drawer,
            ..self
        }
    }

    pub const fn also_with_keys(self) -> Move {
        Move {
            with_keys: true,
            ..self
        }
    }

    pub const fn after(self, wait_ms: u64) -> Move {
        Move { wait_ms, ..self }
    }
}

struct Run {
    from: f32,
    to: f32,
    began: Instant,
    time: Duration,
    wait: Duration,
    curve: Curve,
    /// In the frame that is drawn now.
    is_used: bool,
}

impl Run {
    /// Of its time, from 0 to 1.
    fn done(&self, now: Instant) -> f32 {
        let gone = now.saturating_duration_since(self.began + self.wait);
        if self.time.is_zero() {
            return 1.;
        }
        (gone.as_secs_f32() / self.time.as_secs_f32()).min(1.)
    }

    fn value(&self, now: Instant) -> f32 {
        let done = self.done(now);
        if done >= 1. {
            return self.to;
        }
        self.from + (self.to - self.from) * self.curve.at(done)
    }
}

pub struct Motion {
    pub now: Instant,
    /// Whether the last thing that was used is the keyboard.
    pub keys: bool,
    /// Whether animations are switched off in Windows.
    pub reduced: bool,
    runs: HashMap<Key, Run>,
    is_moving: bool,
}

impl Default for Motion {
    fn default() -> Motion {
        Motion {
            now: Instant::now(),
            keys: false,
            reduced: false,
            runs: HashMap::new(),
            is_moving: false,
        }
    }
}

impl Motion {
    /// Call it before anything is drawn.
    pub fn begin(&mut self, now: Instant, keys: bool) {
        self.now = now;
        self.keys = keys;
        self.is_moving = false;
        for run in self.runs.values_mut() {
            run.is_used = false;
        }
    }

    /// Call it when all is drawn. True if the next frame will look different.
    /// Forgets what wasn't drawn.
    pub fn end(&mut self) -> bool {
        self.runs.retain(|_, run| run.is_used);
        self.is_moving
    }

    /// Something else moves too.
    pub fn go_on(&mut self) {
        self.is_moving = true;
    }

    /// The value on its way to `target`. The first time it is there already.
    pub fn to(&mut self, key: Key, target: f32, how: Move) -> f32 {
        self.from(key, target, target, how)
    }

    /// The same, but the first time it starts at `first`.
    pub fn from(&mut self, key: Key, first: f32, target: f32, how: Move) -> f32 {
        let now = self.now;
        let at_once = (self.keys && !how.with_keys) || (self.reduced && !how.is_fade);
        let run = self.runs.entry(key).or_insert(Run {
            from: first,
            to: first,
            began: now,
            time: Duration::ZERO,
            wait: Duration::ZERO,
            curve: how.curve,
            is_used: true,
        });
        run.is_used = true;
        if run.to != target {
            let value = run.value(now);
            // On the way back it doesn't take longer than it took to get here.
            let share = match run.from == target && run.done(now) < 1. {
                true => ((value - run.from) / (run.to - run.from)).abs(),
                false => 1.,
            };
            *run = Run {
                from: value,
                to: target,
                began: now,
                time: match at_once {
                    true => Duration::ZERO,
                    false => Duration::from_millis(how.ms).mul_f32(share),
                },
                wait: match at_once || self.reduced {
                    true => Duration::ZERO,
                    false => Duration::from_millis(how.wait_ms),
                },
                curve: how.curve,
                is_used: true,
            };
        }
        if run.done(now) < 1. {
            self.is_moving = true;
        }
        run.value(now)
    }

    /// Puts the value there without a way.
    pub fn put(&mut self, key: Key, value: f32) -> f32 {
        let now = self.now;
        self.runs.insert(
            key,
            Run {
                from: value,
                to: value,
                began: now,
                time: Duration::ZERO,
                wait: Duration::ZERO,
                curve: Curve::Out,
                is_used: true,
            },
        );
        value
    }

    /// Between 0 and 1 and back, again and again, `ms` for each way.
    pub fn pulse(&mut self, ms: u64) -> f32 {
        self.is_moving = true;
        let phase = self.phase(2 * ms) * 2.;
        let there = if phase > 1. { 2. - phase } else { phase };
        // Slower at both ends.
        there * there * (3. - 2. * there)
    }

    /// From 0 to 1, again and again.
    pub fn turn(&mut self, ms: u64) -> f32 {
        self.is_moving = true;
        self.phase(ms)
    }

    fn phase(&self, ms: u64) -> f32 {
        static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        let gone = self.now.saturating_duration_since(*START).as_millis() as u64;
        (gone % ms) as f32 / ms as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Key = ("it", 1);

    /// Draws one frame `ms` after the start and gives back the value.
    fn frame(motion: &mut Motion, start: Instant, ms: u64, target: f32) -> f32 {
        motion.begin(start + Duration::from_millis(ms), false);
        let value = motion.to(KEY, target, out(200));
        motion.end();
        value
    }

    #[test]
    fn a_curve_begins_fast_and_ends_slowly() {
        assert_eq!((Curve::Out.at(0.), Curve::Out.at(1.)), (0., 1.));
        assert!(Curve::Out.at(0.2) > 0.5);
        assert!(Curve::Out.at(0.9) > 0.98);
        let steps: Vec<f32> = (0..=20).map(|i| Curve::Drawer.at(i as f32 / 20.)).collect();
        assert!(steps.is_sorted());
    }

    #[test]
    fn the_first_time_it_is_there_at_once() {
        let (mut motion, start) = (Motion::default(), Instant::now());
        assert_eq!(frame(&mut motion, start, 0, 5.), 5.);
        assert!(!motion.is_moving);
    }

    #[test]
    fn it_turns_around_from_where_it_is() {
        let (mut motion, start) = (Motion::default(), Instant::now());
        frame(&mut motion, start, 0, 0.);
        frame(&mut motion, start, 10, 1.);
        let there = frame(&mut motion, start, 60, 1.);
        assert!(there > 0.3 && there < 1., "{there}");
        let turned = frame(&mut motion, start, 60, 0.);
        assert_eq!(turned, there);
        // And the shorter way takes less time.
        assert!(frame(&mut motion, start, 60 + 199, 0.).abs() < 0.001);
        assert!(!motion.is_moving);
    }

    #[test]
    fn with_keys_nothing_moves() {
        let (mut motion, start) = (Motion::default(), Instant::now());
        frame(&mut motion, start, 0, 0.);
        motion.begin(start, true);
        assert_eq!(motion.to(KEY, 1., out(200)), 1.);
        assert!(!motion.end());
        motion.begin(start, true);
        assert!(motion.to(KEY, 0., out(200).also_with_keys()) > 0.);
    }

    #[test]
    fn with_reduced_motion_only_fades_are_left() {
        let (mut motion, start) = (Motion::default(), Instant::now());
        motion.reduced = true;
        motion.begin(start, false);
        assert_eq!(motion.from(("slides", 1), 0., 1., out(200)), 1.);
        assert_eq!(motion.from(("fades", 1), 0., 1., fade(200)), 0.);
    }

    #[test]
    fn what_was_not_drawn_begins_anew() {
        let (mut motion, start) = (Motion::default(), Instant::now());
        frame(&mut motion, start, 0, 0.);
        motion.begin(start, false);
        motion.end();
        assert_eq!(frame(&mut motion, start, 10, 1.), 1.);
    }
}
