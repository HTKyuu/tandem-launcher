//! Automations: who is visited when.

use super::rejoin::{MINUTE, in_game, join};
use super::*;
use crate::model::automation::{Automation, Every, Key, Spot, Step};
use crate::sessions::automations::Progress;

const SPACE: Step = Step::Key(Key::Space);
const SPOT: Spot = Spot { x: 332, y: 279 };

fn on(id: u64, every: Every, steps: &[Step], users: &[u64]) -> Automation {
    Automation {
        id,
        name: String::new(),
        on_since: Some(id),
        every,
        steps: steps.to_vec(),
        users: users.to_vec(),
    }
}

/// These accounts are in the game, and everything is looked after.
async fn watched(users: &[u64], hidden: bool) -> (Arc<Sessions<Fake>>, Fake) {
    let (sessions, fake, _) = in_game(users, hidden).await;
    for &user_id in users {
        fake.open_window(user_id);
    }
    tokio::spawn(sessions.watch_windows());
    tokio::spawn(sessions.watch_automations());
    sleep(MINUTE).await;
    fake.state().began = Instant::now();
    (sessions, fake)
}

impl Fake {
    /// The accounts that were visited since the last call, and after how many
    /// seconds since the beginning.
    fn visits(&self) -> Vec<(u64, u128)> {
        let visits = std::mem::take(&mut self.state().visits).into_iter();
        visits
            .map(|(handle, _, at)| (handle - 100, at / 1000))
            .collect()
    }
}

fn failed(sessions: &Sessions<Fake>) -> Vec<Vec<u64>> {
    let all = sessions.automations().into_iter();
    all.map(|one| one.failed).collect()
}

#[tokio::test(start_paused = true)]
async fn it_runs_at_once_and_then_every_few_minutes() {
    for (every, minutes) in [(Every::One, 1), (Every::Five, 5), (Every::Ten, 10)] {
        let (sessions, fake) = watched(&[1, 2, 3], true).await;
        sessions.set_automations(vec![on(1, every, &[SPACE], &[3, 1])]);

        sleep((2 * minutes * 60 + 5) * SECOND).await;

        // The next run begins so long after the end of the last one.
        let second = u128::from(minutes) * 60 + 2;
        let expected = [(3, 0), (1, 1), (3, second), (1, second + 1)];
        assert_eq!(fake.visits()[..4], expected);
    }
}

#[tokio::test(start_paused = true)]
async fn it_says_when_it_runs_next() {
    let (sessions, _fake) = watched(&[1], true).await;
    assert_eq!(sessions.automations(), []);
    sessions.set_automations(vec![on(1, Every::Ten, &[SPACE], &[1])]);
    sleep(SECOND / 2).await;
    let running = Progress {
        id: 1,
        next_ms: None,
        is_running: true,
        failed: Vec::new(),
    };
    assert_eq!(sessions.automations(), [running]);
    sleep(SECOND).await;
    let [progress] = &sessions.automations()[..] else {
        panic!("it is on");
    };
    assert!(!progress.is_running);
    let left = progress.next_ms.unwrap() - now_ms();
    assert!((590_000..=600_000).contains(&left), "{left}");

    // With nothing to press there is no next time.
    sessions.set_automations(vec![on(1, Every::Ten, &[Step::Click(None)], &[1])]);
    assert_eq!(sessions.automations()[0].next_ms, None);
}

#[tokio::test(start_paused = true)]
async fn other_steps_end_a_run_that_waits() {
    let (sessions, fake) = watched(&[1], true).await;
    let steps = [SPACE, Step::Wait(60), Step::Click(Some(SPOT))];
    sessions.set_automations(vec![on(1, Every::Five, &steps, &[1])]);
    sleep(10 * SECOND).await;
    // Another name or time doesn't matter.
    sessions.set_automations(vec![on(1, Every::One, &steps, &[1])]);
    sleep(SECOND).await;
    assert!(sessions.automations()[0].is_running);

    sessions.set_automations(vec![on(1, Every::One, &steps[..1], &[1])]);
    sleep(50 * SECOND).await;
    assert!(!sessions.automations()[0].is_running);
    assert_eq!(fake.visits(), [(1, 0)]);
    sleep(20 * SECOND).await;
    let presses = fake.state().visits[0].1.clone();
    assert_eq!(presses, [Press::Key(Key::Space)]);
}

#[tokio::test(start_paused = true)]
async fn while_one_waits_the_others_go_on() {
    let (sessions, fake) = watched(&[1, 2, 3], true).await;
    let steps = [
        Step::Click(Some(SPOT)),
        Step::Click(None),
        SPACE,
        Step::Wait(4),
        Step::Wait(6),
        SPACE,
        Step::Wait(60),
    ];
    sessions.set_automations(vec![on(1, Every::One, &steps, &[1, 2, 3])]);
    sleep(30 * SECOND).await;

    let visits = std::mem::take(&mut fake.state().visits);
    let click = Press::Click(SPOT);
    let key = Press::Key(Key::Space);
    let (first, then) = (vec![click, key], vec![key]);
    let seconds = |at: u128| at / 1000;
    let visits: Vec<_> = visits
        .into_iter()
        .map(|(handle, presses, at)| (handle - 100, presses, seconds(at)))
        .collect();
    let expected = [
        (1, first.clone(), 0),
        (2, first.clone(), 1),
        (3, first, 2),
        (1, then.clone(), 11),
        (2, then.clone(), 12),
        (3, then, 13),
    ];
    assert_eq!(visits, expected);
    // The last wait changes nothing.
    sleep(45 * SECOND).await;
    assert_eq!(fake.visits()[0], (1, 74));
}

#[tokio::test(start_paused = true)]
async fn who_isnt_in_a_game_is_skipped() {
    let (sessions, fake) = watched(&[1, 2], true).await;
    fake.say(1, LogEvent::Left).await;
    sleep(10 * SECOND).await;
    fake.state().began = Instant::now();
    sessions.set_automations(vec![on(1, Every::One, &[SPACE], &[1, 2, 9])]);
    sleep(5 * SECOND).await;
    assert_eq!(fake.visits(), [(2, 0)]);
    assert_eq!(failed(&sessions), [Vec::<u64>::new()]);

    join(&fake, 1, &server_of(1)).await;
    sleep(MINUTE).await;
    assert_eq!(fake.visits().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn what_didnt_work_is_said_until_it_does() {
    let (sessions, fake) = watched(&[1, 2], true).await;
    fake.state().refuses.insert(1);
    let steps = [SPACE, Step::Wait(5), SPACE];
    sessions.set_automations(vec![on(1, Every::One, &steps, &[1, 2])]);
    sleep(20 * SECOND).await;
    // The rest wouldn't fit anymore.
    assert_eq!(fake.visits(), [(1, 0), (2, 1), (2, 7)]);
    assert_eq!(failed(&sessions), [[1]]);

    fake.state().refuses.clear();
    sleep(MINUTE).await;
    assert_eq!(failed(&sessions), [Vec::<u64>::new()]);

    // Who isn't in a game anymore is skipped, and that isn't a failure.
    fake.state().refuses.insert(1);
    sleep(2 * MINUTE).await;
    assert_eq!(failed(&sessions), [[1]]);
    fake.say(1, LogEvent::Left).await;
    sleep(2 * MINUTE).await;
    assert_eq!(failed(&sessions), [Vec::<u64>::new()]);
}

#[tokio::test(start_paused = true)]
async fn switched_off_it_stops_before_the_next_account() {
    let (sessions, fake) = watched(&[1, 2, 3], true).await;
    sessions.set_automations(vec![on(1, Every::One, &[SPACE], &[1, 2, 3])]);
    sleep(SECOND + SECOND / 2).await;
    sessions.set_automations(Vec::new());
    sleep(5 * MINUTE).await;
    assert_eq!(fake.visits(), [(1, 0), (2, 1)]);
}

#[tokio::test(start_paused = true)]
async fn an_account_belongs_to_only_one() {
    let (sessions, fake) = watched(&[1, 2], true).await;
    let key = |key| [Step::Key(key)];
    let (first, second) = (
        on(1, Every::Ten, &key(Key::Space), &[1]),
        on(2, Every::Ten, &key(Key::Enter), &[1, 2]),
    );
    sessions.set_automations(vec![second.clone(), first.clone()]);
    sleep(MINUTE).await;
    let mut visits = fake.visits();
    visits.sort_unstable();
    assert_eq!(
        visits.iter().map(|visit| visit.0).collect::<Vec<_>>(),
        [1, 2]
    );

    // The second one gets it once the first is off.
    let off = Automation {
        on_since: None,
        ..first
    };
    sessions.set_automations(vec![second, off]);
    sleep(10 * MINUTE).await;
    let visits = std::mem::take(&mut fake.state().visits);
    let enter = vec![Press::Key(Key::Enter)];
    let what: Vec<_> = visits.into_iter().map(|visit| (visit.0, visit.1)).collect();
    assert_eq!(what, [(101, enter.clone()), (102, enter)]);
}

#[tokio::test(start_paused = true)]
async fn nobody_else_touches_the_window_meanwhile() {
    let (sessions, fake) = watched(&[1], true).await;
    sessions.set_ram_limit(Some(TRIM_ABOVE));
    sleep(SECOND).await;
    fake.told();
    sessions.set_automations(vec![on(1, Every::Ten, &[SPACE], &[1])]);
    sleep(SECOND / 2).await;
    assert!(fake.state().visiting);
    sessions.set_hidden(&[1], false);
    sleep(SECOND / 4).await;
    assert_eq!(fake.told(), []);
    sleep(SECOND).await;
    assert_eq!(fake.told(), [(1, Action::Show)]);
}

#[tokio::test(start_paused = true)]
async fn a_hidden_one_gets_its_limit_back() {
    let (sessions, fake) = watched(&[1], true).await;
    sessions.set_ram_limit(Some(TRIM_ABOVE));
    sleep(SECOND).await;
    fake.told();
    sessions.set_automations(vec![on(1, Every::Ten, &[SPACE], &[1])]);
    sleep(5 * SECOND).await;
    let limit = Action::LimitRam(Some(TRIM_ABOVE));
    assert_eq!(fake.told(), [(1, limit)]);
    assert!(sessions.running()[0].hidden);
}

#[tokio::test(start_paused = true)]
async fn a_shown_one_is_visited_too_and_stays_shown() {
    let (sessions, fake) = watched(&[1], false).await;
    sessions.set_automations(vec![on(1, Every::Ten, &[SPACE], &[1])]);
    sleep(5 * SECOND).await;
    assert_eq!(fake.visits(), [(1, 0)]);
    assert_eq!(fake.told(), []);
}

#[tokio::test(start_paused = true)]
async fn quitting_ends_it() {
    let (sessions, fake) = watched(&[1, 2], true).await;
    sessions.set_automations(vec![on(1, Every::One, &[SPACE], &[1, 2])]);
    sleep(SECOND / 2).await;
    sessions.begin_to_quit();
    sleep(5 * MINUTE).await;
    assert_eq!(fake.visits(), [(1, 0)]);
}
