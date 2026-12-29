//! When clients are measured. How that is done is up to each system.

use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

use super::Reading;

/// Nothing is measured more often.
const EVERY: Duration = Duration::from_secs(1);
/// Who asks once per second can come so much too early. Then the answer waits for
/// the second to be over, instead of being the last one again.
const TOO_EARLY: Duration = Duration::from_millis(100);
/// CPU and GPU are averages between two looks. How long after the first one the
/// second one comes if there was none before.
pub(super) const SECOND_LOOK_AFTER: Duration = Duration::from_millis(250);
/// How long after the last question everything is closed and forgotten.
pub(super) const CLOSE_AFTER: Duration = Duration::from_secs(10);

/// Looks at the clients. It may take two looks to tell how busy one is.
pub(super) trait Measure {
    /// None if the system can't tell.
    fn measure(&mut self, pids: &[u32]) -> Option<Reading>;
}

/// Measures on a thread of its own, because that can take a while. The thread
/// sleeps while nobody asks.
pub struct Meter {
    questions: mpsc::Sender<Question>,
}

struct Question {
    /// Not when its turn comes: the first reading can take a while, and also
    /// answers what was asked meanwhile.
    asked_at: Instant,
    pids: Vec<u32>,
    answer: oneshot::Sender<Option<Reading>>,
}

impl Meter {
    /// `gauge` makes a new one whenever somebody asks again after a while.
    pub(super) fn of<G: Measure>(gauge: impl Fn() -> G + Send + 'static) -> Meter {
        let (questions, receiver) = mpsc::channel();
        thread::spawn(move || answer(&receiver, gauge));
        Meter { questions }
    }

    /// What these clients use. A second question within a second gets the same
    /// answer, also if it is about others. None if the system can't tell.
    pub async fn read(&self, pids: Vec<u32>) -> Option<Reading> {
        let (answer, reading) = oneshot::channel();
        let question = Question {
            asked_at: Instant::now(),
            pids,
            answer,
        };
        self.questions.send(question).ok()?;
        reading.await.ok()?
    }
}

fn answer<G: Measure>(questions: &Receiver<Question>, new_gauge: impl Fn() -> G) {
    while let Ok(mut question) = questions.recv() {
        let mut gauge = new_gauge();
        let mut paced = Paced::default();
        loop {
            let reading = paced.read(question.asked_at, &RealClock, || {
                gauge.measure(&question.pids)
            });
            // Fails only if nobody waits for it anymore.
            let _ = question.answer.send(reading);
            match questions.recv_timeout(CLOSE_AFTER) {
                Ok(next) => question = next,
                Err(_) => break,
            }
        }
    }
}

/// So that tests don't depend on the time.
trait Clock {
    fn now(&self) -> Instant;
    fn sleep(&self, time: Duration);
}

struct RealClock;

impl Clock for RealClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, time: Duration) {
        thread::sleep(time);
    }
}

/// Repeats the last reading until it is time for a new one.
struct Paced<T> {
    /// With the time at which measuring it started.
    last: Option<(Instant, T)>,
}

impl<T> Default for Paced<T> {
    fn default() -> Paced<T> {
        Paced { last: None }
    }
}

impl<T: Clone> Paced<T> {
    fn read(&mut self, asked_at: Instant, clock: &impl Clock, measure: impl FnOnce() -> T) -> T {
        if let Some((started_at, reading)) = &self.last {
            let left =
                |at: Instant| EVERY.saturating_sub(at.saturating_duration_since(*started_at));
            if left(asked_at) > TOO_EARLY {
                return reading.clone();
            }
            // Often over by now, if the question had to wait for its turn.
            clock.sleep(left(clock.now()));
        }
        let started_at = clock.now();
        let reading = measure();
        self.last = Some((started_at, reading.clone()));
        reading
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakeClock(Cell<Instant>);

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            self.0.get()
        }

        fn sleep(&self, time: Duration) {
            self.0.set(self.now() + time);
        }
    }

    #[test]
    fn two_questions_within_a_second_measure_once() {
        let began = Instant::now();
        let clock = FakeClock(Cell::new(began));
        let mut paced = Paced::default();
        let mut measured = 0;
        let mut ask = |after| {
            let asked_at = began + Duration::from_millis(after);
            clock.0.set(asked_at);
            paced.read(asked_at, &clock, || {
                measured += 1;
                measured
            })
        };

        assert_eq!(ask(0), 1);
        assert_eq!(ask(0), 1);
        assert_eq!(ask(800), 1);
        // A little early, so it waits, and then counts as asked after 1000.
        assert_eq!(ask(990), 2);
        assert_eq!(ask(1800), 2);
        assert_eq!(ask(2000), 3);
        assert_eq!(ask(7000), 4);
    }

    #[test]
    fn a_slow_reading_brings_the_next_ones_no_closer() {
        let began = Instant::now();
        let clock = FakeClock(Cell::new(began));
        let mut paced = Paced::default();
        let mut starts = Vec::new();
        // When it was asked, and how long measuring would take, in milliseconds.
        for (asked, takes) in [(0, 2000), (1100, 3), (2150, 3), (2950, 3)] {
            let asked_at = began + Duration::from_millis(asked);
            // Its turn comes once the one before is answered.
            clock.0.set(clock.now().max(asked_at));
            paced.read(asked_at, &clock, || {
                starts.push(clock.now().duration_since(began).as_millis());
                clock.sleep(Duration::from_millis(takes));
            });
        }
        assert_eq!(starts, [0, 2000, 3000]);
    }
}
