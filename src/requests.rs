//! Requests to Roblox that may bring a renewed login. The old one may no longer
//! work then, so quitting waits a moment for them.

use std::mem;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::timeout;

/// How long quitting waits. Then the app ends in any case. It is enough for a Roblox
/// that is just being opened, and closed again.
const FINISH_WITHIN: Duration = Duration::from_secs(10);

/// Counts the requests under way. All clones count together.
#[derive(Clone, Default)]
pub struct Requests(Arc<watch::Sender<State>>);

#[derive(Default)]
struct State {
    under_way: usize,
    closed: bool,
}

/// One request, until its answer is saved.
pub struct UnderWay(Requests);

impl Requests {
    /// Keep the result until the answer is saved. None if the app is quitting:
    /// then nothing new may begin.
    pub fn begin(&self) -> Option<UnderWay> {
        let begun = self.0.send_if_modified(|state| {
            state.under_way += usize::from(!state.closed);
            !state.closed
        });
        begun.then(|| UnderWay(self.clone()))
    }

    /// From now on nothing new begins. False if that was so already.
    pub fn close(&self) -> bool {
        self.0
            .send_if_modified(|state| !mem::replace(&mut state.closed, true))
    }

    /// Whether the app is quitting.
    pub fn is_closed(&self) -> bool {
        self.0.borrow().closed
    }

    /// Returns once the app is quitting.
    pub async fn closed(&self) {
        // Can't fail, the sender is in `self`.
        let _ = self.0.subscribe().wait_for(|state| state.closed).await;
    }

    /// Returns once nothing is under way anymore, or after 10 seconds.
    pub async fn finished(&self) {
        let mut state = self.0.subscribe();
        let none_left = state.wait_for(|state| state.under_way == 0);
        let _ = timeout(FINISH_WITHIN, none_left).await;
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        self.0.0.send_modify(|state| state.under_way -= 1);
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::{Instant, sleep};

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[tokio::test(start_paused = true)]
    async fn quitting_goes_on_once_all_is_done() {
        let requests = Requests::default();
        for seconds in [1, 3] {
            let under_way = requests.begin().unwrap();
            tokio::spawn(async move {
                sleep(seconds * SECOND).await;
                drop(under_way);
            });
        }

        let start = Instant::now();
        requests.close();
        requests.finished().await;

        assert_eq!(start.elapsed(), 3 * SECOND);
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_waits_10_seconds_at_most() {
        let requests = Requests::default();
        let _under_way = requests.begin().unwrap();

        let start = Instant::now();
        requests.close();
        requests.finished().await;

        assert_eq!(start.elapsed(), 10 * SECOND);
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_waits_for_nothing_if_nothing_is_under_way() {
        let requests = Requests::default();
        drop(requests.begin().unwrap());

        let start = Instant::now();
        requests.close();
        requests.finished().await;

        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[test]
    fn nothing_new_begins_while_quitting() {
        let requests = Requests::default();
        let _under_way = requests.begin().unwrap();
        assert!(!requests.is_closed());

        assert!(requests.close());

        assert!(requests.clone().begin().is_none());
        assert!(requests.is_closed());
        assert!(!requests.close());
    }
}
