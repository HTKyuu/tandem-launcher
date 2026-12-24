//! Accounts that rejoin before Roblox kicks them for idling.

use super::rejoin::{MINUTE, idle_kick, in_game, join, phases, starts_again};
use super::*;

/// These accounts are hidden in the game, and those in `active` stay active.
async fn active(users: &[u64], active: &[u64]) -> (Arc<Sessions<Fake>>, Fake) {
    let (sessions, fake, _) = in_game(users, true).await;
    sessions.set_stay_active(active);
    tokio::spawn(sessions.watch_idle(|| mpsc::unbounded_channel().0));
    (sessions, fake)
}

/// How long until the account is started again.
async fn starts_after(fake: &Fake, user_id: u64, most: Duration) -> Option<Duration> {
    let (before, began) = (starts_again(fake, user_id).len(), Instant::now());
    while began.elapsed() < most {
        sleep(SECOND).await;
        if starts_again(fake, user_id).len() > before {
            return Some(began.elapsed());
        }
    }
    None
}

#[tokio::test(start_paused = true)]
async fn it_rejoins_shortly_before_the_kick_and_every_time() {
    let (sessions, fake) = active(&[1, 2], &[1]).await;

    for _ in 0..3 {
        let after = starts_after(&fake, 1, 25 * MINUTE).await.unwrap();
        assert!(after > 18 * MINUTE && after < 20 * MINUTE, "{after:?}");
        sleep(OPENING + SECOND).await;
        join(&fake, 1, &server_of(1)).await;
    }

    assert!(sessions.running().iter().all(|one| one.hidden));
    assert_eq!(phases(&sessions), [Phase::InGame; 2]);
    // Nobody is in its server once it has left, so it takes any.
    assert_eq!(starts_again(&fake, 1), vec![(Some(PLACE), None); 3]);
    assert_eq!(starts_again(&fake, 2), []);
}

#[tokio::test(start_paused = true)]
async fn it_goes_back_to_the_others_one_at_a_time() {
    let (_sessions, fake) = active(&[1, 2], &[1, 2]).await;
    join(&fake, 2, &server_of(1)).await;
    let there = (Some(PLACE), Some(server_of(1)));

    starts_after(&fake, 1, 25 * MINUTE).await.unwrap();
    // 2 is the last one in there, so it waits for 1.
    sleep(15 * SECOND).await;
    assert_eq!(starts_again(&fake, 2), []);
    join(&fake, 1, &server_of(1)).await;
    starts_after(&fake, 2, 5 * SECOND).await.unwrap();

    assert_eq!(starts_again(&fake, 1), vec![there.clone()]);
    assert_eq!(starts_again(&fake, 2), [there]);
}

#[tokio::test(start_paused = true)]
async fn the_last_one_doesnt_wait_until_it_is_kicked() {
    let (_sessions, fake) = active(&[1, 2], &[1, 2]).await;
    join(&fake, 2, &server_of(1)).await;

    starts_after(&fake, 1, 25 * MINUTE).await.unwrap();

    // 1 doesn't arrive.
    let after = starts_after(&fake, 2, MINUTE).await.unwrap();
    assert!(after > 20 * SECOND && after < 40 * SECOND, "{after:?}");
}

#[tokio::test(start_paused = true)]
async fn a_shown_one_is_left_alone() {
    let (sessions, fake) = active(&[1], &[1]).await;
    sleep(10 * MINUTE).await;
    sessions.set_hidden(&[1], false);
    assert_eq!(starts_after(&fake, 1, 30 * MINUTE).await, None);

    // The person may have touched it until then.
    sessions.set_hidden(&[1], true);
    let after = starts_after(&fake, 1, 25 * MINUTE).await.unwrap();
    assert!(after > 18 * MINUTE, "{after:?}");
}

#[tokio::test(start_paused = true)]
async fn one_that_isnt_selected_anymore_stays_where_it_is() {
    let (sessions, fake) = active(&[1], &[1]).await;
    sleep(18 * MINUTE).await;
    sessions.set_stay_active(&[]);
    assert_eq!(starts_after(&fake, 1, 30 * MINUTE).await, None);
}

#[tokio::test(start_paused = true)]
async fn with_many_all_leave_in_time() {
    let everyone: Vec<u64> = (1..=100).collect();
    let (_sessions, fake) = active(&everyone, &everyone).await;
    let first = fake.times();
    sleep(20 * MINUTE).await;

    let times = fake.times();
    assert!(times.len() >= 200, "{}", times.len());
    for (before, after) in first.iter().zip(&times[100..]) {
        let minutes = (after - before) as f64 / 60.;
        assert!((10. ..20.).contains(&minutes), "{minutes}");
    }
}

#[tokio::test(start_paused = true)]
async fn it_tries_again_if_roblox_doesnt_open() {
    let (sessions, fake) = active(&[1], &[1]).await;
    fake.state().errors.insert(1, PlayError::NoConnection);
    starts_after(&fake, 1, 25 * MINUTE).await.unwrap();
    sleep(5 * SECOND).await;
    assert_eq!(phases(&sessions), [Phase::Disconnected]);

    fake.state().errors.clear();
    starts_after(&fake, 1, 2 * MINUTE).await.unwrap();
    sleep(OPENING + SECOND).await;
    join(&fake, 1, &server_of(1)).await;
    assert_eq!(phases(&sessions), [Phase::InGame]);
}

#[tokio::test(start_paused = true)]
async fn one_that_was_kicked_all_the_same_comes_back() {
    let (_sessions, fake) = active(&[1, 2], &[1]).await;
    idle_kick(&fake, 1).await;
    idle_kick(&fake, 2).await;
    sleep(MINUTE / 2).await;
    assert_eq!(starts_again(&fake, 1).len(), 1);
    assert_eq!(starts_again(&fake, 2), []);
}
