//! Makes accounts friends with each other: one of each two sends the request, the
//! other one accepts it.
//!
//! Every account works for itself and at its own pace, so one that Roblox slows
//! down doesn't hold up the others.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until};

use crate::pace::{GAP, Line, Pace, Problem, locked};
use crate::web::{AccountError, Friendship};

/// What it needs from Roblox and the launcher. None of the calls may be dropped
/// halfway.
pub trait Act: Send + Sync + 'static {
    /// How each of the `others` stands to the account.
    fn friendships(
        &self,
        user_id: u64,
        others: Vec<u64>,
    ) -> impl Future<Output = Result<HashMap<u64, Friendship>, AccountError>> + Send;
    fn request(
        &self,
        user_id: u64,
        to: u64,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;
    fn accept(
        &self,
        user_id: u64,
        from: u64,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;
    fn tell(&self, notice: FriendNotice) -> impl Future<Output = ()> + Send;
}

/// What the person should know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FriendNotice {
    /// The account tries again after so many seconds.
    Limited(u64, u64),
    GaveUp(u64),
    LoginExpired(u64),
    HumanCheck(u64),
    NoConnection,
    /// So many accounts are friends with each other now.
    Finished(usize),
    /// So many of all pairs didn't become friends.
    Incomplete(usize, usize),
}

/// For the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Friending {
    pub running: bool,
    pub accounts: Vec<Progress>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub user_id: u64,
    /// With so many of the others it is friends.
    pub friends: usize,
    pub others: usize,
    /// So long until its next request, if it waits because of Roblox.
    pub wait_ms: Option<u64>,
    pub problem: Option<Problem>,
}

/// Two accounts and what has to happen next.
struct Pair {
    sender: u64,
    accepter: u64,
    step: Step,
    /// Roblox has said no once. That can also mean that it is done already, so it
    /// is looked up again, but only once.
    refused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The sender looks how they stand.
    LookUp,
    Request,
    Accept,
    Friends,
    Failed,
}

impl Pair {
    fn is_open(&self) -> bool {
        !matches!(self.step, Step::Friends | Step::Failed)
    }

    fn has(&self, user_id: u64) -> bool {
        self.sender == user_id || self.accepter == user_id
    }

    /// Who has to do the next step.
    fn turn(&self) -> Option<u64> {
        match self.step {
            Step::LookUp | Step::Request => Some(self.sender),
            Step::Accept => Some(self.accepter),
            Step::Friends | Step::Failed => None,
        }
    }
}

enum Next {
    LookUp(Vec<u64>),
    Request(u64),
    Accept(u64),
    /// It is the turn of another account.
    Wait,
    Over,
}

#[derive(Default)]
struct State {
    pairs: Vec<Pair>,
    users: Vec<u64>,
    /// Those that wait because of Roblox, and until when.
    waiting: HashMap<u64, Instant>,
    problems: HashMap<u64, Problem>,
    ended: bool,
}

impl State {
    fn next(&self, user_id: u64) -> Next {
        let mut mine = self
            .pairs
            .iter()
            .filter(|pair| pair.turn() == Some(user_id));
        let unknown = mine.clone().filter(|pair| pair.step == Step::LookUp);
        let unknown: Vec<u64> = unknown.map(|pair| pair.accepter).collect();
        if !unknown.is_empty() {
            return Next::LookUp(unknown);
        }
        // First what makes a pair complete.
        if let Some(pair) = mine.clone().find(|pair| pair.step == Step::Accept) {
            return Next::Accept(pair.sender);
        }
        if let Some(pair) = mine.next() {
            return Next::Request(pair.accepter);
        }
        let is_open = |pair: &Pair| pair.is_open() && pair.has(user_id);
        if self.pairs.iter().any(is_open) {
            Next::Wait
        } else {
            Next::Over
        }
    }

    fn pair(&mut self, one: u64, other: u64) -> Option<&mut Pair> {
        let mut pairs = self.pairs.iter_mut();
        pairs.find(|pair| pair.is_open() && pair.has(one) && pair.has(other))
    }

    fn found(&mut self, user_id: u64, other: u64, friendship: Friendship) {
        let Some(pair) = self.pair(user_id, other) else {
            return;
        };
        pair.step = match friendship {
            Friendship::Friends => Step::Friends,
            Friendship::NotFriends => Step::Request,
            Friendship::RequestSent => Step::Accept,
            Friendship::RequestReceived => {
                (pair.sender, pair.accepter) = (other, user_id);
                Step::Accept
            }
        };
    }

    fn refused(&mut self, user_id: u64, other: u64) {
        let gave_up: Vec<u64> = self.problems.keys().copied().collect();
        if let Some(pair) = self.pair(user_id, other) {
            // Nobody would look it up anymore if its sender gave up.
            pair.step = if pair.refused || gave_up.contains(&pair.sender) {
                Step::Failed
            } else {
                Step::LookUp
            };
            pair.refused = true;
        }
    }

    /// Nothing can happen anymore that needs this account.
    fn drop_out(&mut self, user_id: u64) {
        self.waiting.remove(&user_id);
        for pair in &mut self.pairs {
            let is_needed = pair.has(user_id) && pair.step != Step::Accept;
            if pair.is_open() && (is_needed || pair.accepter == user_id) {
                pair.step = Step::Failed;
            }
        }
    }
}

/// What the window can start, stop and look at. One at a time.
#[derive(Default)]
pub struct Friends(Mutex<Option<Arc<Run>>>);

struct Run {
    state: Mutex<State>,
    /// Whenever a pair has got to its next step.
    changed: watch::Sender<()>,
    line: Line,
}

impl Friends {
    /// Makes all of them friends with each other. Each may be in it only once.
    /// Returns at once. False if it is still busy or there is nothing to do.
    pub fn start<A: Act>(&self, act: Arc<A>, users: &[u64]) -> bool {
        let mut current = locked(&self.0);
        let is_busy = current.as_ref().is_some_and(|run| !run.state().ended);
        if is_busy || users.len() < 2 {
            return false;
        }
        let run = Arc::new(Run::new(users));
        *current = Some(run.clone());
        tokio::spawn(run.go(act));
        true
    }

    /// What is on its way to Roblox still comes to its end.
    pub fn stop(&self) {
        if let Some(run) = &*locked(&self.0) {
            run.line.stop();
        }
    }

    /// The account is about to be removed.
    pub fn leave(&self, user_id: u64) {
        if let Some(run) = &*locked(&self.0) {
            let mut state = run.state();
            state.users.retain(|&user| user != user_id);
            state.pairs.retain(|pair| !pair.has(user_id));
            state.waiting.remove(&user_id);
            drop(state);
            run.changed.send_replace(());
        }
    }

    /// Also how it ended, until the next one starts.
    pub fn progress(&self) -> Friending {
        let current = locked(&self.0).clone();
        current.map_or_else(Friending::default, |run| run.progress())
    }
}

impl Run {
    fn new(users: &[u64]) -> Run {
        let mut pairs = Vec::new();
        for (i, &one) in users.iter().enumerate() {
            for (j, &other) in users.iter().enumerate().skip(i + 1) {
                // So that everybody sends about as many as they accept.
                let (sender, accepter) = if (i + j) % 2 == 1 {
                    (one, other)
                } else {
                    (other, one)
                };
                pairs.push(Pair {
                    sender,
                    accepter,
                    step: Step::LookUp,
                    refused: false,
                });
            }
        }
        Run {
            state: Mutex::new(State {
                pairs,
                users: users.to_vec(),
                ..State::default()
            }),
            changed: watch::Sender::new(()),
            line: Line::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.state)
    }

    async fn go<A: Act>(self: Arc<Self>, act: Arc<A>) {
        let users = self.state().users.clone();
        let mut workers = JoinSet::new();
        for user_id in users {
            let (run, act) = (self.clone(), act.clone());
            workers.spawn(async move { run.work(&*act, user_id).await });
        }
        while workers.join_next().await.is_some() {}

        let (count, failed, all) = {
            let mut state = self.state();
            state.ended = true;
            state.waiting.clear();
            let is_missing = |pair: &&Pair| pair.step != Step::Friends;
            (
                state.users.len(),
                state.pairs.iter().filter(is_missing).count(),
                state.pairs.len(),
            )
        };
        // With fewer the others were removed meanwhile.
        if !self.line.is_stopped() && count >= 2 {
            let notice = if failed == 0 {
                FriendNotice::Finished(count)
            } else {
                FriendNotice::Incomplete(failed, all)
            };
            act.tell(notice).await;
        }
    }

    /// Does what this account has to do, until nothing is left.
    async fn work<A: Act>(&self, act: &A, user_id: u64) {
        let mut changed = self.changed.subscribe();
        let mut pace = Pace::default();
        loop {
            if self.line.is_stopped() {
                return;
            }
            changed.borrow_and_update();
            let next = self.state().next(user_id);
            match next {
                Next::Over => {
                    self.state().waiting.remove(&user_id);
                    return;
                }
                Next::Wait => {
                    self.state().waiting.remove(&user_id);
                    tokio::select! {
                        _ = changed.changed() => {}
                        () = self.line.stopped() => {}
                    }
                    continue;
                }
                _ if Instant::now() < pace.next => {
                    // The usual gap is nothing to look at.
                    if pace.next - Instant::now() > GAP {
                        self.state().waiting.insert(user_id, pace.next);
                    }
                    tokio::select! {
                        () = sleep_until(pace.next) => {}
                        _ = changed.changed() => {}
                        () = self.line.stopped() => {}
                    }
                    // There may be something better to do by now, or nothing.
                    continue;
                }
                _ => {}
            }
            self.state().waiting.remove(&user_id);
            if !self.line.keep_apart().await {
                return;
            }
            // Others may have been removed or given up while it stood in line.
            let next = self.state().next(user_id);
            if matches!(next, Next::Wait | Next::Over) {
                continue;
            }
            let result = self.step(act, user_id, &next).await;
            self.changed.send_replace(());
            // Nobody wants to hear of it anymore.
            if result.is_err() && (self.line.is_stopped() || !self.state().users.contains(&user_id))
            {
                return;
            }
            match result {
                Ok(()) => pace.went(),
                Err(AccountError::Limited(asked)) => {
                    let Some(wait) = pace.was_too_fast(asked) else {
                        let notice = FriendNotice::GaveUp(user_id);
                        return self.give_up(act, user_id, Problem::Limited, notice).await;
                    };
                    if self.line.may_tell() {
                        act.tell(FriendNotice::Limited(user_id, wait.as_secs()))
                            .await;
                    }
                }
                Err(AccountError::LoginExpired) => {
                    let notice = FriendNotice::LoginExpired(user_id);
                    return self
                        .give_up(act, user_id, Problem::LoginExpired, notice)
                        .await;
                }
                Err(AccountError::HumanCheck) => {
                    let notice = FriendNotice::HumanCheck(user_id);
                    return self
                        .give_up(act, user_id, Problem::HumanCheck, notice)
                        .await;
                }
                Err(AccountError::NoConnection) if pace.lost_connection() => {}
                Err(AccountError::NoConnection) => {
                    // The others would only find out the same.
                    if self.line.stop() {
                        act.tell(FriendNotice::NoConnection).await;
                    }
                    return;
                }
                Err(AccountError::Quitting) => {
                    self.line.stop();
                    return;
                }
                // `step` has dealt with it.
                Err(AccountError::Refused) => pace.went(),
            }
        }
    }

    async fn step<A: Act>(&self, act: &A, user_id: u64, next: &Next) -> Result<(), AccountError> {
        match next {
            Next::LookUp(others) => {
                let found = act.friendships(user_id, others.clone()).await;
                let mut state = self.state();
                match found {
                    Ok(found) => {
                        for &other in others {
                            let friendship = found.get(&other).copied();
                            let friendship = friendship.unwrap_or(Friendship::NotFriends);
                            state.found(user_id, other, friendship);
                        }
                        Ok(())
                    }
                    Err(AccountError::Refused) => {
                        // It works without, except where it was to say why it didn't.
                        for &other in others {
                            if let Some(pair) = state.pair(user_id, other) {
                                pair.step = if pair.refused {
                                    Step::Failed
                                } else {
                                    Step::Request
                                };
                            }
                        }
                        Err(AccountError::Refused)
                    }
                    Err(error) => Err(error),
                }
            }
            &Next::Request(to) => {
                let result = act.request(user_id, to).await;
                self.went(user_id, to, Step::Accept, result)
            }
            &Next::Accept(from) => {
                let result = act.accept(user_id, from).await;
                self.went(user_id, from, Step::Friends, result)
            }
            Next::Wait | Next::Over => Ok(()),
        }
    }

    fn went(
        &self,
        user_id: u64,
        other: u64,
        then: Step,
        result: Result<(), AccountError>,
    ) -> Result<(), AccountError> {
        let mut state = self.state();
        match result {
            Ok(()) => {
                if let Some(pair) = state.pair(user_id, other) {
                    pair.step = then;
                }
            }
            Err(AccountError::Refused) => state.refused(user_id, other),
            Err(_) => {}
        }
        result
    }

    async fn give_up<A: Act>(&self, act: &A, user_id: u64, why: Problem, notice: FriendNotice) {
        {
            let mut state = self.state();
            state.drop_out(user_id);
            state.problems.insert(user_id, why);
        }
        self.changed.send_replace(());
        act.tell(notice).await;
    }

    fn progress(&self) -> Friending {
        let state = self.state();
        let now = Instant::now();
        // Of all pairs of each account, and of those that are friends. There can be
        // half a million pairs.
        let mut counts: HashMap<u64, (usize, usize)> = HashMap::new();
        for pair in &state.pairs {
            for user_id in [pair.sender, pair.accepter] {
                let (all, friends) = counts.entry(user_id).or_default();
                *all += 1;
                *friends += usize::from(pair.step == Step::Friends);
            }
        }
        let progress = |&user_id: &u64| {
            let (others, friends) = counts.get(&user_id).copied().unwrap_or_default();
            let wait = state.waiting.get(&user_id);
            Progress {
                user_id,
                friends,
                others,
                wait_ms: wait.map(|until| (*until - now).as_millis() as u64),
                problem: state.problems.get(&user_id).copied(),
            }
        };
        Friending {
            running: !state.ended,
            accounts: state.users.iter().map(progress).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pace::SPACING;
    use std::collections::{HashSet, VecDeque};
    use std::time::Duration;
    use tokio::time::sleep;

    /// A Roblox that knows who is friends with whom.
    #[derive(Default)]
    struct Fake(Mutex<World>);

    #[derive(Default)]
    struct World {
        requests: HashSet<(u64, u64)>,
        friends: HashSet<(u64, u64)>,
        /// What the account gets instead for its next calls.
        errors: HashMap<u64, VecDeque<AccountError>>,
        /// What it always gets.
        always: HashMap<u64, AccountError>,
        calls: Vec<(Instant, u64)>,
        told: Vec<FriendNotice>,
    }

    impl Fake {
        fn world(&self) -> MutexGuard<'_, World> {
            locked(&self.0)
        }

        fn called(&self, user_id: u64) -> Result<(), AccountError> {
            let mut world = self.world();
            world.calls.push((Instant::now(), user_id));
            if let Some(&error) = world.always.get(&user_id) {
                return Err(error);
            }
            let error = world.errors.get_mut(&user_id).and_then(VecDeque::pop_front);
            error.map_or(Ok(()), Err)
        }

        fn are_friends(&self, one: u64, other: u64) -> bool {
            let friends = &self.world().friends;
            friends.contains(&(one.min(other), one.max(other)))
        }

        fn fails(&self, user_id: u64, errors: &[AccountError]) {
            let errors = errors.iter().copied().collect();
            self.world().errors.insert(user_id, errors);
        }

        /// The seconds between the calls of the account.
        fn gaps(&self, user_id: u64) -> Vec<u64> {
            let world = self.world();
            let mine = world.calls.iter().filter(|call| call.1 == user_id);
            let times: Vec<Instant> = mine.map(|call| call.0).collect();
            let gaps = times.windows(2).map(|two| (two[1] - two[0]).as_secs());
            gaps.collect()
        }
    }

    impl Act for Fake {
        async fn friendships(
            &self,
            user_id: u64,
            others: Vec<u64>,
        ) -> Result<HashMap<u64, Friendship>, AccountError> {
            self.called(user_id)?;
            let of = |other: u64| {
                if self.are_friends(user_id, other) {
                    Friendship::Friends
                } else if self.world().requests.contains(&(user_id, other)) {
                    Friendship::RequestSent
                } else if self.world().requests.contains(&(other, user_id)) {
                    Friendship::RequestReceived
                } else {
                    Friendship::NotFriends
                }
            };
            Ok(others.into_iter().map(|other| (other, of(other))).collect())
        }

        async fn request(&self, user_id: u64, to: u64) -> Result<(), AccountError> {
            self.called(user_id)?;
            if self.are_friends(user_id, to) || !self.world().requests.insert((user_id, to)) {
                return Err(AccountError::Refused);
            }
            Ok(())
        }

        async fn accept(&self, user_id: u64, from: u64) -> Result<(), AccountError> {
            self.called(user_id)?;
            let mut world = self.world();
            if !world.requests.remove(&(from, user_id)) {
                return Err(AccountError::Refused);
            }
            world.friends.insert((from.min(user_id), from.max(user_id)));
            Ok(())
        }

        async fn tell(&self, notice: FriendNotice) {
            self.world().told.push(notice);
        }
    }

    const LIMITED: AccountError = AccountError::Limited(None);

    async fn end(friends: &Friends) {
        while friends.progress().running {
            sleep(Duration::from_millis(50)).await;
        }
        // The last notice comes right after.
        sleep(Duration::from_millis(50)).await;
    }

    async fn run(fake: &Arc<Fake>, users: &[u64]) -> Friending {
        let friends = Friends::default();
        assert!(friends.start(fake.clone(), users));
        end(&friends).await;
        friends.progress()
    }

    fn friends_of(progress: &Friending) -> Vec<usize> {
        progress.accounts.iter().map(|one| one.friends).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn everybody_gets_friends_with_everybody() {
        let fake = Arc::new(Fake::default());
        let progress = run(&fake, &[1, 2, 3, 4, 5]).await;

        assert_eq!(fake.world().friends.len(), 10);
        assert_eq!(friends_of(&progress), [4; 5]);
        assert_eq!(progress.accounts[0].others, 4);
        assert_eq!(fake.world().told, [FriendNotice::Finished(5)]);
        for user_id in 1..=5 {
            assert!(fake.gaps(user_id).iter().all(|&gap| gap >= 1));
        }
        let world = fake.world();
        let apart = world.calls.windows(2).map(|two| two[1].0 - two[0].0);
        assert!(apart.min() >= Some(SPACING));
    }

    #[tokio::test(start_paused = true)]
    async fn what_is_there_already_isnt_asked_for_again() {
        let fake = Arc::new(Fake::default());
        fake.world().friends.insert((1, 2));
        // Whoever would send it: one has it already, the other way round.
        fake.world().requests.extend([(1, 3), (3, 2)]);
        run(&fake, &[1, 2, 3]).await;

        assert_eq!(fake.world().friends.len(), 3);
        // Three look it up at most, and two accept.
        assert!(fake.world().calls.len() <= 5);
    }

    #[tokio::test(start_paused = true)]
    async fn who_is_too_fast_waits_longer_and_longer_and_the_others_go_on() {
        let fake = Arc::new(Fake::default());
        fake.fails(1, &[LIMITED, LIMITED, LIMITED]);
        let friends = Friends::default();
        friends.start(fake.clone(), &[1, 2, 3]);

        sleep(Duration::from_secs(12)).await;
        assert!(fake.are_friends(2, 3));
        let progress = friends.progress();
        let wait = progress.accounts[0].wait_ms.unwrap();
        assert!((2_000..=4_000).contains(&wait), "{wait}");
        assert_eq!(progress.accounts[1].wait_ms, None);
        let limited = |seconds| FriendNotice::Limited(1, seconds);
        assert_eq!(fake.world().told, [limited(15)]);

        end(&friends).await;
        let told = [
            limited(15),
            limited(30),
            limited(60),
            FriendNotice::Finished(3),
        ];
        assert_eq!(fake.world().told, told);
        let gaps = fake.gaps(1);
        assert_eq!(gaps[..3], [15, 30, 60]);
        // From then on it stays that slow.
        assert!(gaps[3..].iter().all(|&gap| gap >= 60), "{gaps:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn roblox_may_ask_for_a_longer_wait() {
        let fake = Arc::new(Fake::default());
        let asked = |seconds| AccountError::Limited(Some(Duration::from_secs(seconds)));
        fake.fails(1, &[asked(40), asked(1)]);
        run(&fake, &[1, 2]).await;

        assert_eq!(fake.gaps(1)[..2], [40, 30]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_gives_up_in_the_end_but_not_the_others() {
        let fake = Arc::new(Fake::default());
        fake.world().always.insert(1, LIMITED);
        let progress = run(&fake, &[1, 2, 3]).await;

        assert_eq!(fake.gaps(1), [15, 30, 60, 120, 240]);
        assert_eq!(progress.accounts[0].problem, Some(Problem::Limited));
        assert_eq!(friends_of(&progress), [0, 1, 1]);
        let world = fake.world();
        let last = [FriendNotice::GaveUp(1), FriendNotice::Incomplete(2, 3)];
        assert_eq!(world.told[world.told.len() - 2..], last);
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_that_cant_go_on_only_stops_itself() {
        for (error, problem, notice) in [
            (
                AccountError::LoginExpired,
                Problem::LoginExpired,
                FriendNotice::LoginExpired(2),
            ),
            (
                AccountError::HumanCheck,
                Problem::HumanCheck,
                FriendNotice::HumanCheck(2),
            ),
        ] {
            let fake = Arc::new(Fake::default());
            fake.world().always.insert(2, error);
            let progress = run(&fake, &[1, 2, 3]).await;

            assert_eq!(progress.accounts[1].problem, Some(problem));
            assert!(fake.are_friends(1, 3));
            assert_eq!(fake.world().told, [notice, FriendNotice::Incomplete(2, 3)]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_no_is_looked_up_once() {
        // The first call of each is to look it up.
        let fake = Arc::new(Fake::default());
        fake.world().errors = HashMap::from([(1, [AccountError::Refused; 2].into())]);
        run(&fake, &[1, 2]).await;
        assert!(fake.are_friends(1, 2));

        let fake = Arc::new(Fake::default());
        fake.world().always.insert(1, AccountError::Refused);
        let progress = run(&fake, &[1, 2]).await;
        assert_eq!(friends_of(&progress), [0, 0]);
        assert_eq!(progress.accounts[0].problem, None);
        assert_eq!(fake.world().told, [FriendNotice::Incomplete(1, 1)]);
        assert!(fake.world().calls.len() <= 4);
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_connection_all_stop_with_one_notice() {
        let fake = Arc::new(Fake::default());
        for user_id in 1..=3 {
            fake.world()
                .always
                .insert(user_id, AccountError::NoConnection);
        }
        run(&fake, &[1, 2, 3]).await;
        assert_eq!(fake.world().told, [FriendNotice::NoConnection]);
    }

    #[tokio::test(start_paused = true)]
    async fn it_can_be_stopped_while_it_waits_and_started_again() {
        let fake = Arc::new(Fake::default());
        fake.fails(1, &[LIMITED]);
        let friends = Friends::default();
        assert!(!friends.start(fake.clone(), &[1]));
        assert!(friends.start(fake.clone(), &[1, 2]));
        assert!(!friends.start(fake.clone(), &[1, 2]));
        sleep(Duration::from_secs(5)).await;
        assert!(friends.progress().running);

        friends.stop();
        sleep(Duration::from_millis(100)).await;
        assert!(!friends.progress().running);
        assert_eq!(fake.world().told, [FriendNotice::Limited(1, 15)]);

        assert!(friends.start(fake.clone(), &[1, 2]));
        end(&friends).await;
        assert!(fake.are_friends(1, 2));
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_comes_back_ends_nothing() {
        let fake = Arc::new(Fake::default());
        fake.fails(1, &[AccountError::NoConnection; 2]);
        run(&fake, &[1, 2]).await;
        assert_eq!(fake.world().told, [FriendNotice::Finished(2)]);
    }

    #[tokio::test(start_paused = true)]
    async fn it_ends_when_the_sender_gave_up_and_the_accepter_is_refused() {
        let fake = Arc::new(Fake::default());
        let friends = Friends::default();
        // 1 sends to 2 and gives up at 3, before 2 has accepted.
        fake.world().always.insert(2, LIMITED);
        friends.start(fake.clone(), &[1, 2, 3, 4]);
        while !fake.world().requests.contains(&(1, 2)) {
            sleep(Duration::from_millis(50)).await;
        }
        fake.world().always =
            HashMap::from([(1, AccountError::HumanCheck), (2, AccountError::Refused)]);
        tokio::time::timeout(Duration::from_secs(3600), end(&friends))
            .await
            .expect("it hangs");
        assert!(fake.are_friends(3, 4));
        assert!(!friends.progress().running);
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_doesnt_wait_until_everybody_had_their_turn() {
        let fake = Arc::new(Fake::default());
        let friends = Friends::default();
        let users: Vec<u64> = (1..=50).collect();
        friends.start(fake.clone(), &users);
        sleep(Duration::from_millis(500)).await;
        friends.stop();
        sleep(Duration::from_millis(20)).await;
        assert!(!friends.progress().running);
        assert!(fake.world().calls.len() <= 3);
        assert_eq!(fake.world().told, []);
    }

    #[tokio::test(start_paused = true)]
    async fn many_slow_ones_are_told_three_at_a_time_but_giving_up_always() {
        let fake = Arc::new(Fake::default());
        let users: Vec<u64> = (1..=6).collect();
        for &user_id in &users {
            fake.world().always.insert(user_id, LIMITED);
        }
        run(&fake, &users).await;
        let world = fake.world();
        let first = world
            .told
            .iter()
            .filter(|told| matches!(told, FriendNotice::Limited(_, 15)));
        assert_eq!(first.count(), 3);
        let gave_up = world
            .told
            .iter()
            .filter(|told| matches!(told, FriendNotice::GaveUp(_)));
        // The last one has nobody left to try it with.
        assert_eq!(gave_up.count(), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_waits_long_and_is_removed_holds_up_nobody() {
        let fake = Arc::new(Fake::default());
        let long = AccountError::Limited(Some(Duration::from_secs(900)));
        fake.fails(1, &[long]);
        let friends = Friends::default();
        friends.start(fake.clone(), &[1, 2, 3]);
        sleep(Duration::from_secs(30)).await;
        assert!(friends.progress().accounts[0].wait_ms.is_some());
        friends.leave(1);
        sleep(Duration::from_millis(50)).await;
        assert!(!friends.progress().running);
        assert_eq!(friends_of(&friends.progress()), [1, 1]);
        let told = [FriendNotice::Limited(1, 900), FriendNotice::Finished(2)];
        assert_eq!(fake.world().told, told);
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_can_be_removed_meanwhile() {
        let fake = Arc::new(Fake::default());
        let friends = Friends::default();
        friends.leave(1);
        friends.start(fake.clone(), &[1, 2, 3]);
        friends.leave(1);
        end(&friends).await;
        assert!(fake.are_friends(2, 3));
        assert_eq!(fake.world().friends.len(), 1);
        assert_eq!(fake.world().told, [FriendNotice::Finished(2)]);
    }
}
