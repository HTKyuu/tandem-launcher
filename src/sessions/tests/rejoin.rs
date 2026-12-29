//! Accounts that fall out of their game, and those that start again.

use super::*;

pub const MINUTE: Duration = Duration::from_secs(60);
const SAME_SERVER: bool = true;
const ANY_SERVER: bool = false;
const IDLE: u32 = 278;
const KICKED_BY_THE_GAME: u32 = 267;

pub type Told = mpsc::UnboundedReceiver<Notice>;

/// These accounts, hidden or not, each in the game on a server of its own.
pub async fn in_game(users: &[u64], hidden: bool) -> (Arc<Sessions<Fake>>, Fake, Told) {
    let (sessions, fake) = sessions(None);
    let (sender, notices) = mpsc::unbounded_channel();
    let shown = if hidden { &[][..] } else { users };
    sessions
        .play(users, Some(PLACE), false, shown, sender)
        .await;
    for &user_id in users {
        join(&fake, user_id, &server_of(user_id)).await;
    }
    (sessions, fake, notices)
}

pub async fn join(fake: &Fake, user_id: u64, game_id: &str) {
    fake.say(user_id, joining(game_id, PLACE)).await;
    fake.say(user_id, LogEvent::Joined).await;
}

fn reason(code: Option<u32>, reason: Option<&str>) -> LogEvent {
    LogEvent::Disconnected {
        code,
        reason: reason.map(String::from),
        for_idling: reason.map(|reason| reason.contains("idle")),
    }
}

/// What comes with every end of a connection.
async fn disconnect(fake: &Fake, user_id: u64) {
    fake.say(user_id, LogEvent::ClientDisconnect).await;
    fake.say(user_id, LogEvent::ConnectionEnded).await;
}

/// Roblox kicks it for idling. Until that is noted.
async fn idle_kick(fake: &Fake, user_id: u64) {
    fake.say(user_id, reason(Some(IDLE), None)).await;
    disconnect(fake, user_id).await;
    sleep(5 * SECOND).await;
}

fn rejoin(sessions: &Sessions<Fake>, users: &[u64], same_server: bool) -> Told {
    let (sender, notices) = mpsc::unbounded_channel();
    sessions.rejoin(users, same_server, sender);
    notices
}

/// The places and game ids of all starts of the account but the first.
fn starts_again(fake: &Fake, user_id: u64) -> Vec<(Option<u64>, Option<String>)> {
    let state = fake.state();
    let starts = state.starts.iter().filter(|start| start.0 == user_id);
    let targets = starts.map(|start| (start.1.place_id, start.1.game_id.clone()));
    targets.skip(1).collect()
}

pub fn phases(sessions: &Sessions<Fake>) -> Vec<Phase> {
    let running = sessions.running();
    running.iter().map(|running| running.phase).collect()
}

#[tokio::test(start_paused = true)]
async fn an_idle_kick_is_told_apart() {
    for (codes, phase) in [
        (vec![IDLE], Phase::Kicked),
        // The client may answer with a code of its own.
        (vec![IDLE, 285], Phase::Kicked),
        (vec![285, IDLE], Phase::Kicked),
        (vec![KICKED_BY_THE_GAME], Phase::Disconnected),
        (vec![277], Phase::Disconnected),
        (vec![288], Phase::Disconnected),
    ] {
        let (sessions, fake, _notices) = in_game(&[1], false).await;
        let before = one(&sessions);
        sleep(MINUTE).await;

        fake.say(1, LogEvent::ClientDisconnect).await;
        for &code in &codes {
            fake.say(1, reason(Some(code), None)).await;
        }
        fake.say(1, reason(None, Some("This is why"))).await;
        fake.say(1, LogEvent::ConnectionEnded).await;

        // It could still be on its way to another server.
        sleep(4 * SECOND).await;
        assert_eq!(one(&sessions), before);
        sleep(SECOND).await;
        let after = Running {
            phase,
            reason: Some("This is why".into()),
            ..before
        };
        assert_eq!(one(&sessions), after, "{codes:?}");
        // It is open, but playing again needs a new one.
        let again = sessions.play_through(&[1], Some(PLACE), true).await;
        assert_eq!(again, [Notice::CloseFirst(1)]);
    }
}

#[tokio::test(start_paused = true)]
async fn an_idle_kick_without_a_code() {
    let cases = [
        (true, 18 * MINUTE + 50 * SECOND, Phase::Disconnected),
        (true, 19 * MINUTE + 10 * SECOND, Phase::Kicked),
        (true, 21 * MINUTE + 50 * SECOND, Phase::Kicked),
        (true, 22 * MINUTE + 10 * SECOND, Phase::Disconnected),
        (false, 20 * MINUTE, Phase::Disconnected),
    ];
    for (hidden, after, phase) in cases {
        let (sessions, fake, _notices) = in_game(&[1], hidden).await;
        sleep(after).await;
        disconnect(&fake, 1).await;
        sleep(5 * SECOND).await;
        assert_eq!(one(&sessions).phase, phase, "{hidden} {after:?}");
        assert_eq!(one(&sessions).place_id, Some(PLACE));
        assert_eq!(one(&sessions).game_id, Some(server_of(1)));
    }

    // A teleport begins a new visit.
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sleep(15 * MINUTE).await;
    join(&fake, 1, &server_of(2)).await;
    sleep(5 * MINUTE).await;
    disconnect(&fake, 1).await;
    sleep(5 * SECOND).await;
    assert_eq!(one(&sessions).phase, Phase::Disconnected);

    // From when it was hidden, if that was later.
    for (minutes, phase) in [(10, Phase::Disconnected), (20, Phase::Kicked)] {
        let (sessions, fake, _notices) = in_game(&[1], false).await;
        sleep(10 * MINUTE).await;
        sessions.set_hidden(&[1], true);
        sleep(minutes * MINUTE).await;
        disconnect(&fake, 1).await;
        sleep(5 * SECOND).await;
        assert_eq!(one(&sessions).phase, phase);
    }
}

#[tokio::test(start_paused = true)]
async fn without_a_code_the_sentence_decides_before_the_time() {
    let cases = [
        (20, Some("Too many deaths"), Phase::Disconnected),
        (20, None, Phase::Kicked),
        (20, Some("You were idle"), Phase::Kicked),
        (3, Some("You were idle"), Phase::Kicked),
        (3, None, Phase::Disconnected),
    ];
    for (minutes, sentence, phase) in cases {
        let (sessions, fake, _notices) = in_game(&[1], true).await;
        sleep(minutes * MINUTE).await;
        if sentence.is_some() {
            fake.say(1, reason(None, sentence)).await;
        }
        disconnect(&fake, 1).await;
        sleep(5 * SECOND).await;
        assert_eq!(one(&sessions).phase, phase, "{minutes} {sentence:?}");
    }

    // A code comes before both.
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    sleep(20 * MINUTE).await;
    fake.say(1, reason(None, Some("You were idle"))).await;
    fake.say(1, reason(Some(KICKED_BY_THE_GAME), None)).await;
    sleep(MINUTE).await;
    assert_eq!(one(&sessions).phase, Phase::Disconnected);
    assert_eq!(starts_again(&fake, 1), []);
}

#[tokio::test(start_paused = true)]
async fn what_somebody_ended_never_rejoins() {
    for code in [KICKED_BY_THE_GAME, 264, 285, 288] {
        let (sessions, fake, mut notices) = in_game(&[1], true).await;
        sessions.set_rejoin(true);
        // Just when Roblox would kick it for idling.
        sleep(20 * MINUTE).await;
        fake.say(1, reason(Some(code), Some("Go away"))).await;
        disconnect(&fake, 1).await;

        sleep(60 * MINUTE).await;

        assert_eq!(one(&sessions).phase, Phase::Disconnected);
        assert_eq!(starts_again(&fake, 1), []);
        assert!(fake.state().closed.is_empty());
        assert_eq!(all(&mut notices), []);
    }
}

#[tokio::test(start_paused = true)]
async fn a_teleport_is_no_kick() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    // Each time it ends just when Roblox would kick it for idling.
    for number in [7, 8] {
        sleep(20 * MINUTE).await;
        disconnect(&fake, 1).await;
        fake.say(1, LogEvent::Teleported).await;
        join(&fake, 1, &server_of(number)).await;
        // This one is still about the server before.
        fake.say(1, LogEvent::ClientDisconnect).await;
        sleep(MINUTE).await;
        assert_eq!(one(&sessions).phase, Phase::InGame);
        assert_eq!(one(&sessions).game_id, Some(server_of(number)));
    }

    // A server that has to start first takes longer.
    sleep(19 * MINUTE).await;
    disconnect(&fake, 1).await;
    fake.say(1, LogEvent::Teleported).await;
    sleep(30 * SECOND).await;
    assert_eq!(one(&sessions).phase, Phase::Joining);
    join(&fake, 1, &server_of(9)).await;
    assert_eq!(one(&sessions).game_id, Some(server_of(9)));

    // Nobody knows which server this one is.
    sleep(20 * MINUTE).await;
    disconnect(&fake, 1).await;
    fake.say(1, LogEvent::Joined).await;
    sleep(MINUTE).await;
    assert_eq!(one(&sessions).phase, Phase::InGame);
    assert_eq!(one(&sessions).game_id, None);

    assert_eq!(starts_again(&fake, 1), []);
}

#[tokio::test(start_paused = true)]
async fn leaving_is_no_kick() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    sleep(20 * MINUTE).await;

    fake.say(1, LogEvent::Left).await;
    disconnect(&fake, 1).await;
    sleep(MINUTE).await;

    assert_eq!(one(&sessions).phase, Phase::InApp);
    assert_eq!(starts_again(&fake, 1), []);
}

#[tokio::test(start_paused = true)]
async fn leaving_after_the_kick_changes_nothing() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    fake.say(1, reason(Some(IDLE), None)).await;
    disconnect(&fake, 1).await;
    for _ in 0..2 {
        fake.say(1, LogEvent::Left).await;
        sleep(5 * SECOND).await;
        assert_eq!(one(&sessions).phase, Phase::Kicked);
        assert_eq!(one(&sessions).game_id, Some(server_of(1)));
    }

    // The person joins again in the same window.
    join(&fake, 1, &server_of(2)).await;
    assert_eq!(one(&sessions).phase, Phase::InGame);
    assert_eq!(one(&sessions).reason, None);
}

#[tokio::test(start_paused = true)]
async fn a_kick_right_after_joining_counts() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;

    disconnect(&fake, 1).await;
    sleep(5 * SECOND).await;

    assert_eq!(one(&sessions).phase, Phase::Disconnected);
}

#[tokio::test(start_paused = true)]
async fn rejoin_goes_to_the_same_server() {
    let (sessions, fake, _notices) = in_game(&[1, 2], true).await;

    let mut notices = rejoin(&sessions, &[1], SAME_SERVER);
    // Roblox takes a second to close, and the lines it writes then say nothing.
    sleep(SECOND / 2).await;
    fake.say(1, LogEvent::Left).await;
    assert_eq!(phases(&sessions), [Phase::Starting, Phase::InGame]);
    assert_eq!(starts_again(&fake, 1), []);
    // What the person wants meanwhile counts for the new one.
    sessions.set_hidden(&[1], false);
    sleep(SECOND + OPENING).await;

    assert_eq!(fake.state().closed, [handle(1)]);
    let target = (Some(PLACE), Some(server_of(1)));
    assert_eq!(starts_again(&fake, 1), [target]);
    assert_eq!(users(&sessions), [1, 2]);
    join(&fake, 1, &server_of(1)).await;
    assert_eq!(phases(&sessions), [Phase::InGame; 2]);
    let hidden = sessions.running().into_iter().map(|r| r.hidden);
    assert_eq!(hidden.collect::<Vec<_>>(), [false, true]);

    // Also one that was kicked, and into the place it was in last.
    fake.say(2, joining(&server_of(9), OTHER_PLACE)).await;
    fake.say(2, LogEvent::Joined).await;
    idle_kick(&fake, 2).await;
    assert_eq!(phases(&sessions), [Phase::InGame, Phase::Kicked]);
    rejoin(&sessions, &[2, 99], SAME_SERVER);
    sleep(2 * SECOND + OPENING).await;
    let target = (Some(OTHER_PLACE), Some(server_of(9)));
    assert_eq!(starts_again(&fake, 2), [target]);
    assert!(sessions.running()[1].hidden);
    assert_eq!(all(&mut notices), []);
}

#[tokio::test(start_paused = true)]
async fn restart_goes_anywhere() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;

    rejoin(&sessions, &[1], ANY_SERVER);
    sleep(2 * SECOND + OPENING).await;

    assert_eq!(starts_again(&fake, 1), [(Some(PLACE), None)]);
    assert!(one(&sessions).hidden);
    // Without a log it is the same as after Play.
    sleep(JOIN_WITHIN).await;
    assert_eq!(one(&sessions).phase, Phase::Failed);
    assert_eq!(one(&sessions).game_id, None);
}

#[tokio::test(start_paused = true)]
async fn rejoining_twice_starts_once() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;

    // At once, while it closes, while it starts and once it is open.
    rejoin(&sessions, &[1, 1], SAME_SERVER);
    for _ in 0..6 {
        rejoin(&sessions, &[1], ANY_SERVER);
        sleep(SECOND).await;
    }
    sleep(MINUTE / 2).await;

    assert_eq!(starts_again(&fake, 1).len(), 1);
    assert_eq!(fake.state().closed.len(), 1);
}

/// If all of them left at once, Roblox could end their server.
#[tokio::test(start_paused = true)]
async fn several_rejoin_one_after_another() {
    let (sessions, fake, _notices) = in_game(&[1, 2, 3], true).await;
    let began = fake.state().began.elapsed().as_secs();

    rejoin(&sessions, &[1, 2, 3], SAME_SERVER);
    sleep(2 * SECOND).await;
    assert_eq!(
        phases(&sessions),
        [Phase::Starting, Phase::InGame, Phase::InGame]
    );
    // One that starts with Play waits for its turn too, but not for all of them.
    let playing = play(&sessions, &[4]);
    sleep(20 * SECOND).await;

    playing.await.unwrap();
    let order: Vec<u64> = fake.targets()[3..].iter().map(|start| start.0).collect();
    assert_eq!(order, [1, 4, 2, 3]);
    // A second to close, and three to open.
    let times: Vec<u64> = fake.times()[3..].iter().map(|time| time - began).collect();
    assert_eq!(times, [1, 4, 8, 12]);
}

#[tokio::test(start_paused = true)]
async fn closing_cancels_a_rejoin() {
    // While it waits for its turn, while it closes and while it starts.
    for (after, starts) in [(0, 0), (SECOND.as_millis() / 2, 0), (2000, 1)] {
        let (sessions, fake, _notices) = in_game(&[1], true).await;
        let mut notices = rejoin(&sessions, &[1], SAME_SERVER);
        sleep(Duration::from_millis(after as u64)).await;

        sessions.close(1).await;
        sleep(MINUTE).await;

        assert_eq!(sessions.running(), []);
        assert_eq!(starts_again(&fake, 1).len(), starts);
        assert!(fake.state().clients.is_empty());
        assert_eq!(all(&mut notices), []);
    }
}

#[tokio::test(start_paused = true)]
async fn a_rejoin_that_cannot_start_is_told_like_play() {
    let (sessions, fake, _notices) = in_game(&[1, 2], true).await;
    fake.state().errors.insert(1, PlayError::LoginExpired);

    let mut notices = rejoin(&sessions, &[1, 2], SAME_SERVER);
    sleep(MINUTE / 2).await;

    let expired = Notice::Failed(1, PlayError::LoginExpired);
    assert_eq!(all(&mut notices), [expired]);
    assert_eq!(users(&sessions), [2]);
    assert_eq!(starts_again(&fake, 2).len(), 1);
}

/// Its Roblox could still come and be taken for the next one's.
#[tokio::test(start_paused = true)]
async fn after_a_timeout_the_next_one_waits() {
    let (sessions, fake, _notices) = in_game(&[1, 2], true).await;
    fake.state().errors.insert(1, PlayError::TimedOut);
    let began = fake.state().began.elapsed().as_secs();

    rejoin(&sessions, &[1, 2], SAME_SERVER);
    sleep(MINUTE / 2).await;

    let times: Vec<u64> = fake.times()[2..].iter().map(|time| time - began).collect();
    assert_eq!(times, [1, 1 + 3 + 10 + 1]);
}

#[tokio::test(start_paused = true)]
async fn nothing_rejoins_while_the_launcher_quits() {
    let (sessions, fake, _notices) = in_game(&[1, 2, 3], true).await;
    tokio::spawn(sessions.watch_windows());
    sessions.set_rejoin(true);
    rejoin(&sessions, &[1, 2], SAME_SERVER);
    sleep(SECOND / 2).await;

    // 1 is just being closed.
    sessions.put_back_hidden().await;
    idle_kick(&fake, 3).await;
    rejoin(&sessions, &[2], SAME_SERVER);
    sleep(5 * MINUTE).await;

    assert_eq!(fake.targets().len(), 3);
    assert_eq!(fake.state().closed, [handle(1)]);
    assert_eq!(users(&sessions), [2, 3]);
    assert_eq!(phases(&sessions), [Phase::InGame, Phase::Kicked]);
}

#[tokio::test(start_paused = true)]
async fn auto_rejoin_is_off_by_default() {
    let (sessions, fake, mut notices) = in_game(&[1], true).await;

    idle_kick(&fake, 1).await;
    sleep(60 * MINUTE).await;

    assert_eq!(one(&sessions).phase, Phase::Kicked);
    assert_eq!(starts_again(&fake, 1), []);
    // Turned on later it counts only for later kicks.
    sessions.set_rejoin(true);
    sleep(60 * MINUTE).await;
    assert_eq!(starts_again(&fake, 1), []);
    assert_eq!(all(&mut notices), []);
}

#[tokio::test(start_paused = true)]
async fn auto_rejoin_stays_hidden() {
    let (sessions, fake, mut notices) = in_game(&[1, 2], true).await;
    tokio::spawn(sessions.watch_windows());
    sessions.set_rejoin(true);
    // The person looks at 2, which is the wish that counts from then on.
    sessions.set_hidden(&[2], false);
    sleep(20 * MINUTE).await;
    fake.told();

    // One has the code, and the other one only the time.
    disconnect(&fake, 1).await;
    fake.say(2, reason(Some(IDLE), None)).await;
    sleep(MINUTE / 2).await;
    for user_id in [1, 2] {
        let target = (Some(PLACE), Some(server_of(user_id)));
        assert_eq!(starts_again(&fake, user_id), [target]);
        fake.open_window(user_id);
        join(&fake, user_id, &server_of(user_id)).await;
    }
    sleep(SECOND).await;

    assert_eq!(phases(&sessions), [Phase::InGame; 2]);
    let hidden = sessions.running().into_iter().map(|r| r.hidden);
    assert_eq!(hidden.collect::<Vec<_>>(), [true, false]);
    assert_eq!(fake.told(), [(1, Action::Hide)]);
    assert_eq!(all(&mut notices), []);
}

#[tokio::test(start_paused = true)]
async fn many_that_are_kicked_together_rejoin_one_after_another() {
    let everyone: Vec<u64> = (1..=49).collect();
    let (sessions, fake, _notices) = in_game(&everyone, true).await;
    sessions.set_rejoin(true);
    sleep(20 * MINUTE).await;
    for &user_id in &everyone {
        fake.say(user_id, reason(Some(IDLE), None)).await;
    }

    sleep(5 * SECOND).await;
    for &user_id in &everyone {
        sleep(SECOND + OPENING).await;
        join(&fake, user_id, &server_of(user_id)).await;
    }
    sleep(5 * MINUTE).await;

    // The fake refuses two starts at once.
    let again = fake.targets().split_off(49);
    let expected = everyone.iter().map(|&id| (id, Some(server_of(id))));
    assert_eq!(again, expected.collect::<Vec<_>>());
    let times = fake.times().split_off(49);
    assert!(times.windows(2).all(|two| two[1] - two[0] == 4));
}

/// First the same server, then any.
fn three_tries() -> [(Option<u64>, Option<String>); 3] {
    let place = Some(PLACE);
    [(place, Some(server_of(1))), (place, None), (place, None)]
}

#[tokio::test(start_paused = true)]
async fn auto_rejoin_stops_after_three() {
    // It can't be opened, or it never gets into the game.
    for error in [Some(PlayError::TooManyRequests), None] {
        let (sessions, fake, mut notices) = in_game(&[1], true).await;
        sessions.set_rejoin(true);
        if let Some(error) = error {
            fake.state().errors.insert(1, error);
        }

        idle_kick(&fake, 1).await;
        sleep(60 * MINUTE).await;

        assert_eq!(starts_again(&fake, 1), three_tries());
        assert_eq!(all(&mut notices), [Notice::RejoinFailed(1)]);
        let running = one(&sessions);
        let phase = error.map_or(Phase::Failed, |_| Phase::Kicked);
        assert_eq!(running.phase, phase);
        assert!(running.hidden);

        // Its menu still knows the server.
        fake.state().errors.clear();
        rejoin(&sessions, &[1], SAME_SERVER);
        sleep(2 * SECOND + OPENING).await;
        assert_eq!(starts_again(&fake, 1)[3], three_tries()[0]);
        assert_eq!(one(&sessions).phase, Phase::Starting);
    }
}

#[tokio::test(start_paused = true)]
async fn a_row_without_roblox_can_be_closed() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    fake.state().errors.insert(1, PlayError::TooManyRequests);
    idle_kick(&fake, 1).await;
    sleep(MINUTE).await;
    assert_eq!(one(&sessions).phase, Phase::Kicked);

    sessions.close(1).await;

    assert_eq!(sessions.running(), []);
}

#[tokio::test(start_paused = true)]
async fn ten_minutes_in_the_game_reset_the_count() {
    let (sessions, fake, mut notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    for minutes in [20, 9, 9, 11, 9] {
        sleep(minutes * MINUTE).await;
        idle_kick(&fake, 1).await;
        sleep(30 * SECOND).await;
        join(&fake, 1, &server_of(1)).await;
    }

    let [same, any, _] = three_tries();
    let expected = [same.clone(), any.clone(), any.clone(), same, any];
    assert_eq!(starts_again(&fake, 1), expected);
    assert_eq!(all(&mut notices), []);
}

#[tokio::test(start_paused = true)]
async fn turning_it_off_stops_what_has_not_begun() {
    let (sessions, fake, mut notices) = in_game(&[1, 2], true).await;
    sessions.set_rejoin(true);
    for user_id in [1, 2] {
        fake.say(user_id, reason(Some(IDLE), None)).await;
    }
    sleep(6 * SECOND).await;
    assert_eq!(phases(&sessions), [Phase::Starting, Phase::Kicked]);

    sessions.set_rejoin(false);
    sleep(60 * MINUTE).await;

    // 1 was under way. It never joined, and isn't tried again.
    assert_eq!(starts_again(&fake, 1).len(), 1);
    assert_eq!(starts_again(&fake, 2).len(), 0);
    assert_eq!(phases(&sessions), [Phase::Failed, Phase::Kicked]);
    assert_eq!(all(&mut notices), []);
}

#[tokio::test(start_paused = true)]
async fn a_rejoin_that_ends_by_itself_is_tried_again() {
    for hidden in [true, false] {
        let (sessions, fake, _notices) = in_game(&[1], hidden).await;
        sessions.set_rejoin(true);
        idle_kick(&fake, 1).await;
        sleep(10 * SECOND).await;

        fake.end(1, Ok(())).await;
        sleep(20 * SECOND).await;

        // Nobody can close a hidden window by hand, but a visible one.
        let tries = if hidden { 2 } else { 1 };
        assert_eq!(starts_again(&fake, 1), three_tries()[..tries]);
        assert_eq!(sessions.running().len(), tries - 1);
    }
}

#[tokio::test(start_paused = true)]
async fn one_that_got_in_meanwhile_does_not_rejoin() {
    let (sessions, fake, _notices) = in_game(&[1, 2], true).await;
    sessions.set_rejoin(true);
    for user_id in [1, 2] {
        fake.say(user_id, reason(Some(IDLE), None)).await;
    }
    sleep(6 * SECOND).await;
    assert_eq!(phases(&sessions), [Phase::Starting, Phase::Kicked]);

    // The person pressed Reconnect in its window.
    join(&fake, 2, &server_of(2)).await;
    sleep(MINUTE).await;

    assert_eq!(starts_again(&fake, 2), []);
    assert_eq!(sessions.running()[1].phase, Phase::InGame);
}

/// Roblox goes back to its home page if it can't join.
#[tokio::test(start_paused = true)]
async fn a_hidden_rejoin_that_leaves_before_it_joined_is_tried_again() {
    for says_joining in [true, false] {
        let (sessions, fake, mut notices) = in_game(&[1], true).await;
        sessions.set_rejoin(true);
        idle_kick(&fake, 1).await;
        for number in 1..=3 {
            // Up to 10 seconds of waiting, 1 to close and 3 to open.
            sleep(16 * SECOND).await;
            assert_eq!(starts_again(&fake, 1), three_tries()[..number]);
            if says_joining {
                fake.say(1, joining(&server_of(1), PLACE)).await;
            }
            fake.say(1, LogEvent::Left).await;
        }
        sleep(60 * MINUTE).await;

        assert_eq!(starts_again(&fake, 1), three_tries());
        assert_eq!(all(&mut notices), [Notice::RejoinFailed(1)]);
        assert_eq!(one(&sessions).phase, Phase::Failed);
        assert_eq!(one(&sessions).game_id, Some(server_of(1)));
    }
}

#[tokio::test(start_paused = true)]
async fn a_shown_rejoin_that_leaves_before_it_joined_is_tried_again() {
    let (sessions, fake, mut notices) = in_game(&[1], false).await;
    sessions.set_rejoin(true);
    idle_kick(&fake, 1).await;
    for number in 1..=3 {
        // 5 seconds until it counts, 10 of waiting, 1 to close and 3 to open.
        sleep(20 * SECOND).await;
        assert_eq!(starts_again(&fake, 1), three_tries()[..number]);
        fake.say(1, LogEvent::Left).await;
        sleep(4 * SECOND).await;
        assert_eq!(one(&sessions).phase, Phase::Starting);
    }
    sleep(60 * MINUTE).await;

    assert_eq!(starts_again(&fake, 1), three_tries());
    assert_eq!(all(&mut notices), [Notice::RejoinFailed(1)]);
    assert_eq!(one(&sessions).phase, Phase::Failed);
    assert_eq!(one(&sessions).game_id, Some(server_of(1)));
}

#[tokio::test(start_paused = true)]
async fn a_shown_rejoin_whose_window_is_closed_goes() {
    let (sessions, fake, mut notices) = in_game(&[1], false).await;
    sessions.set_rejoin(true);
    idle_kick(&fake, 1).await;
    sleep(10 * SECOND).await;

    fake.say(1, LogEvent::Left).await;
    sleep(4 * SECOND).await;
    fake.end(1, Ok(())).await;
    sleep(60 * MINUTE).await;

    assert_eq!(sessions.running(), []);
    assert_eq!(starts_again(&fake, 1).len(), 1);
    assert_eq!(all(&mut notices), []);
}

/// Only who looked during this very try took over.
#[tokio::test(start_paused = true)]
async fn showing_it_counts_only_for_one_try() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    idle_kick(&fake, 1).await;
    sleep(10 * SECOND).await;
    fake.say(1, LogEvent::Left).await;
    // While the second one waits.
    sleep(SECOND).await;
    sessions.set_hidden(&[1], false);
    sleep(20 * SECOND).await;
    assert_eq!(starts_again(&fake, 1).len(), 2);

    fake.say(1, LogEvent::Left).await;
    sleep(20 * SECOND).await;

    assert_eq!(starts_again(&fake, 1).len(), 3);
}

#[tokio::test(start_paused = true)]
async fn one_that_was_only_looked_at_is_tried_again() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    idle_kick(&fake, 1).await;
    sleep(10 * SECOND).await;
    sessions.set_hidden(&[1], false);
    sleep(SECOND).await;
    sessions.set_hidden(&[1], true);

    fake.say(1, LogEvent::Left).await;
    sleep(20 * SECOND).await;

    assert_eq!(starts_again(&fake, 1).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_rejoin_the_person_leaves_stays_alone() {
    let (sessions, fake, mut notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    idle_kick(&fake, 1).await;
    sleep(10 * SECOND).await;

    sessions.set_hidden(&[1], false);
    fake.say(1, LogEvent::Left).await;
    // Also if its window is hidden again and ends then.
    sessions.set_hidden(&[1], true);
    sleep(60 * MINUTE).await;
    assert_eq!(one(&sessions).phase, Phase::InApp);
    fake.end(1, Ok(())).await;
    sleep(60 * MINUTE).await;

    assert_eq!(sessions.running(), []);
    assert_eq!(starts_again(&fake, 1).len(), 1);
    assert_eq!(all(&mut notices), []);
}

#[tokio::test(start_paused = true)]
async fn one_that_does_not_close_holds_up_nobody() {
    let (sessions, fake, _notices) = in_game(&[1, 2], true).await;
    let before = one_of(&sessions, 1);
    fake.state().stuck.insert(1);

    let mut notices = rejoin(&sessions, &[1, 2], SAME_SERVER);
    sleep(SECOND).await;
    let playing = play(&sessions, &[3]);
    sleep(30 * SECOND).await;

    assert!(playing.is_finished());
    assert_eq!(all(&mut notices), [Notice::NotClosed(1)]);
    assert_eq!(starts_again(&fake, 1), []);
    assert_eq!(starts_again(&fake, 2).len(), 1);
    assert_eq!(fake.targets().last().unwrap().0, 2);
    assert_eq!(one_of(&sessions, 1), before);

    // It can be tried again. This time its log says that it left the game.
    rejoin(&sessions, &[1], SAME_SERVER);
    sleep(SECOND).await;
    fake.say(1, LogEvent::Left).await;
    sleep(MINUTE).await;
    let after = Running {
        phase: Phase::Disconnected,
        ..before
    };
    assert_eq!(one_of(&sessions, 1), after);

    fake.state().stuck.clear();
    sessions.close(1).await;
    sleep(SECOND).await;
    assert_eq!(users(&sessions), [2, 3]);
}

/// What its log says while it doesn't close.
#[tokio::test(start_paused = true)]
async fn one_that_does_not_close_shows_what_is_true_then() {
    let on_the_way = joining(&server_of(5), OTHER_PLACE);
    let teleport = [
        LogEvent::ClientDisconnect,
        LogEvent::ConnectionEnded,
        on_the_way.clone(),
        LogEvent::Joined,
        LogEvent::ClientDisconnect,
    ];
    let lost = [LogEvent::ClientDisconnect, LogEvent::ConnectionEnded];
    let old = (Some(PLACE), Some(server_of(1)));
    let new = (Some(OTHER_PLACE), Some(server_of(5)));
    for (events, phase, (place_id, game_id)) in [
        (&teleport[..], Phase::InGame, new.clone()),
        (&[on_the_way][..], Phase::Failed, new),
        // Closing it did that, though Roblox kicks for idling at this time.
        (&lost[..], Phase::Disconnected, old),
    ] {
        let (sessions, fake, mut notices) = in_game(&[1, 2], true).await;
        sleep(20 * MINUTE).await;
        fake.state().stuck.insert(1);
        rejoin(&sessions, &[1], SAME_SERVER);
        sleep(SECOND).await;
        for event in events {
            fake.say(1, event.clone()).await;
        }
        assert_eq!(one_of(&sessions, 1).phase, Phase::Starting);
        sleep(2 * MINUTE).await;

        let running = one_of(&sessions, 1);
        assert_eq!(running.phase, phase);
        assert_eq!((running.place_id, running.game_id), (place_id, game_id));
        assert!(running.hidden);
        assert_eq!(all(&mut notices), []);

        // It can be tried again, and closed.
        fake.state().stuck.clear();
        rejoin(&sessions, &[1], ANY_SERVER);
        sleep(2 * SECOND + OPENING).await;
        assert_eq!(starts_again(&fake, 1), [(place_id, None)]);
    }
}

#[tokio::test(start_paused = true)]
async fn one_that_updates_while_it_is_closed_starts() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    fake.state().stuck.insert(1);
    rejoin(&sessions, &[1], SAME_SERVER);
    sleep(SECOND).await;
    fake.update(1, true).await;
    sleep(20 * SECOND).await;

    assert_eq!(one(&sessions).phase, Phase::Starting);
    assert_eq!(one(&sessions).game_id, None);
}

/// The limit of its join runs out just while it doesn't close.
#[tokio::test(start_paused = true)]
async fn a_join_that_fails_while_it_does_not_close_is_noted() {
    let everyone = [2, 3, 4, 5, 1];
    let (sessions, fake, _notices) = in_game(&everyone, true).await;
    fake.state().stuck.extend(everyone);
    // The others take 15 seconds each, and 1 begins to join while it waits.
    rejoin(&sessions, &everyone, SAME_SERVER);
    sleep(SECOND).await;
    fake.say(1, joining(&server_of(6), PLACE)).await;
    sleep(50 * SECOND).await;
    assert_eq!(one_of(&sessions, 1).phase, Phase::Joining);

    sleep(MINUTE).await;

    assert_eq!(one_of(&sessions, 1).phase, Phase::Failed);
    assert_eq!(one_of(&sessions, 1).game_id, Some(server_of(6)));
}

fn one_of(sessions: &Sessions<Fake>, user_id: u64) -> Running {
    let mut running = sessions.running().into_iter();
    running.find(|running| running.user_id == user_id).unwrap()
}

#[tokio::test(start_paused = true)]
async fn one_the_person_closes_and_that_stays_open_holds_up_nobody() {
    let (sessions, fake, _notices) = in_game(&[1, 2], true).await;
    fake.state().stuck.insert(1);
    let mut notices = rejoin(&sessions, &[1, 2], SAME_SERVER);
    sleep(2 * SECOND).await;

    sessions.close(1).await;
    sleep(30 * SECOND).await;

    assert_eq!(starts_again(&fake, 2).len(), 1);
    assert_eq!(all(&mut notices), []);
}

#[tokio::test(start_paused = true)]
async fn a_try_waits_while_the_account_joins_by_itself() {
    // It gets in, or it doesn't.
    for gets_in in [true, false] {
        let (sessions, fake, _notices) = in_game(&[1, 2], true).await;
        sessions.set_rejoin(true);
        for user_id in [1, 2] {
            fake.say(user_id, reason(Some(IDLE), None)).await;
        }
        sleep(6 * SECOND).await;
        fake.say(2, joining(&server_of(2), PLACE)).await;
        sleep(30 * SECOND).await;
        assert_eq!(one_of(&sessions, 2).phase, Phase::Joining);
        assert_eq!(starts_again(&fake, 2), []);

        if gets_in {
            fake.say(2, LogEvent::Joined).await;
        }
        sleep(40 * SECOND).await;

        let expected = (Some(PLACE), Some(server_of(2)));
        let starts = starts_again(&fake, 2);
        assert_eq!(starts, if gets_in { vec![] } else { vec![expected] });
    }
}

#[tokio::test(start_paused = true)]
async fn what_trying_cannot_help_is_told_at_once() {
    for error in [PlayError::LoginExpired, PlayError::NotInstalled] {
        for during_update in [false, true] {
            let (sessions, fake, mut notices) = in_game(&[1], true).await;
            sessions.set_rejoin(true);
            if during_update {
                idle_kick(&fake, 1).await;
                sleep(10 * SECOND).await;
                fake.update(1, true).await;
                fake.end(1, Err(error)).await;
            } else {
                fake.state().errors.insert(1, error);
                idle_kick(&fake, 1).await;
            }
            sleep(60 * MINUTE).await;

            assert_eq!(starts_again(&fake, 1).len(), 1);
            assert_eq!(all(&mut notices), [Notice::Failed(1, error)]);
            assert_eq!(one(&sessions).phase, Phase::Kicked);
            assert_eq!(one(&sessions).game_id, Some(server_of(1)));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn nobody_is_closed_while_its_person_solves_a_check() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    idle_kick(&fake, 1).await;
    while one(&sessions).phase != Phase::Failed {
        sleep(SECOND).await;
    }
    // Just before the next try.
    fake.say(1, LogEvent::CheckShown).await;
    let closed = fake.state().closed.len();
    sleep(5 * MINUTE).await;
    assert_eq!(one(&sessions).phase, Phase::Verifying);
    assert_eq!(fake.state().closed.len(), closed);

    fake.say(1, LogEvent::CheckSolved).await;
    join(&fake, 1, &server_of(1)).await;
    sleep(5 * MINUTE).await;
    assert_eq!(one(&sessions).phase, Phase::InGame);
    assert_eq!(starts_again(&fake, 1).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn everybody_goes_back_to_the_private_server() {
    let (sessions, fake) = sessions(None);
    sessions.set_rejoin(true);
    let goal = Goal {
        place_id: Some(PLACE),
        link_code: Some(Secret::new("0912")),
    };
    let (sender, _notices) = mpsc::unbounded_channel();
    sessions.play(&[1], goal.clone(), true, &[], sender).await;
    join(&fake, 1, &server_of(1)).await;
    // The game takes it to another of its places.
    fake.say(1, joining(&server_of(2), OTHER_PLACE)).await;
    fake.say(1, LogEvent::Joined).await;

    for same_server in [true, false] {
        let _notices = rejoin(&sessions, &[1], same_server);
        sleep(MINUTE).await;
        join(&fake, 1, &server_of(1)).await;
    }
    idle_kick(&fake, 1).await;
    sleep(MINUTE).await;

    let state = fake.state();
    assert_eq!(state.starts.len(), 4);
    for start in &state.starts {
        assert_eq!(start.1.place_id, Some(PLACE));
        assert_eq!(start.1.link_code, goal.link_code);
        assert_eq!(start.1.game_id, None);
    }
}

#[tokio::test(start_paused = true)]
async fn an_update_during_a_rejoin_keeps_its_server() {
    for works in [true, false] {
        let (sessions, fake, mut notices) = in_game(&[1], true).await;
        sessions.set_rejoin(true);
        idle_kick(&fake, 1).await;
        sleep(10 * SECOND).await;
        fake.update(1, true).await;

        // The starter asks this before it opens the new client.
        let route = fake.state().clients[&handle(1)].route.clone();
        let target = Target {
            place_id: Some(PLACE),
            game_id: Some(server_of(1)),
            light: true,
            link_code: None,
        };
        assert_eq!(route(), Some(target));
        if works {
            fake.update(1, false).await;
            join(&fake, 1, &server_of(1)).await;
        } else {
            fake.end(1, Err(PlayError::Other)).await;
        }
        sleep(MINUTE / 2).await;

        let phase = if works {
            Phase::InGame
        } else {
            Phase::Starting
        };
        assert_eq!(one(&sessions).phase, phase);
        let tries = if works { 1 } else { 2 };
        assert_eq!(starts_again(&fake, 1), three_tries()[..tries]);
        assert!(one(&sessions).hidden);
        assert_eq!(all(&mut notices), []);
    }
}

/// It got in, so what comes later is no failed rejoin.
#[tokio::test(start_paused = true)]
async fn a_failed_teleport_after_a_rejoin_is_left_alone() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    idle_kick(&fake, 1).await;
    sleep(10 * SECOND).await;
    join(&fake, 1, &server_of(1)).await;

    fake.say(1, joining(&server_of(2), OTHER_PLACE)).await;
    sleep(5 * MINUTE).await;

    assert_eq!(one(&sessions).phase, Phase::Failed);
    assert_eq!(starts_again(&fake, 1).len(), 1);
}

const LOST: u32 = 277;

/// The connection breaks. Until that is noted.
async fn lose_connection(fake: &Fake, user_id: u64) {
    fake.say(user_id, reason(Some(LOST), None)).await;
    disconnect(fake, user_id).await;
    sleep(5 * SECOND).await;
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_rejoins_if_the_person_wants_that() {
    let said = [
        vec![reason(Some(LOST), None)],
        // The client may answer with a code of its own.
        vec![reason(Some(285), None), reason(Some(LOST), None)],
        vec![reason(None, Some("Lost connection to the server"))],
        // No reason at all.
        vec![],
    ];
    for lines in said {
        for wanted in [true, false] {
            let (sessions, fake, mut notices) = in_game(&[1], true).await;
            sessions.set_rejoin(wanted);
            sleep(3 * MINUTE).await;
            for line in &lines {
                fake.say(1, line.clone()).await;
            }
            disconnect(&fake, 1).await;
            sleep(5 * SECOND).await;
            if !wanted {
                assert_eq!(one(&sessions).phase, Phase::Disconnected);
                sleep(60 * MINUTE).await;
                assert_eq!(starts_again(&fake, 1), []);
                continue;
            }
            sleep(5 * SECOND).await;
            assert_eq!(starts_again(&fake, 1), three_tries()[..1], "{lines:?}");
            join(&fake, 1, &server_of(1)).await;
            sleep(MINUTE).await;
            assert_eq!(one(&sessions).phase, Phase::InGame);
            assert!(one(&sessions).hidden);
            assert_eq!(all(&mut notices), []);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_breaks_again_and_again_is_left_alone() {
    let (sessions, fake, mut notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    for _ in 0..4 {
        lose_connection(&fake, 1).await;
        sleep(20 * SECOND).await;
        if starts_again(&fake, 1).len() < 3 || one(&sessions).phase != Phase::Disconnected {
            join(&fake, 1, &server_of(1)).await;
            sleep(MINUTE).await;
        }
    }
    sleep(60 * MINUTE).await;

    assert_eq!(starts_again(&fake, 1), three_tries());
    assert_eq!(all(&mut notices), [Notice::RejoinFailed(1)]);
    assert_eq!(one(&sessions).phase, Phase::Disconnected);
}

#[tokio::test(start_paused = true)]
async fn without_internet_it_goes_on_until_that_is_back() {
    let (sessions, fake, mut notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    fake.state().errors.insert(1, PlayError::NoConnection);
    lose_connection(&fake, 1).await;
    sleep(30 * MINUTE).await;

    // It isn't called an idle kick meanwhile.
    assert_eq!(one(&sessions).phase, Phase::Disconnected);
    assert_eq!(sessions.open(), 1);
    assert_eq!(all(&mut notices), []);
    let tries = starts_again(&fake, 1).len();
    assert!((50..=61).contains(&tries), "{tries}");

    fake.state().errors.clear();
    sleep(MINUTE).await;
    assert_eq!(starts_again(&fake, 1).last(), Some(&three_tries()[0]));
    join(&fake, 1, &server_of(1)).await;
    assert_eq!(one(&sessions).phase, Phase::InGame);

    // All tries are still there.
    fake.state().errors.insert(1, PlayError::TooManyRequests);
    let before = starts_again(&fake, 1).len();
    sleep(11 * MINUTE).await;
    lose_connection(&fake, 1).await;
    sleep(10 * MINUTE).await;
    assert_eq!(starts_again(&fake, 1).len(), before + 3);
    assert_eq!(all(&mut notices), [Notice::RejoinFailed(1)]);
    // Without a Roblox and without a plan it doesn't count as open.
    assert_eq!(sessions.open(), 0);
}

#[tokio::test(start_paused = true)]
async fn turning_it_off_ends_the_waiting_for_the_internet() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    fake.state().errors.insert(1, PlayError::NoConnection);
    lose_connection(&fake, 1).await;
    sleep(MINUTE).await;
    sessions.set_rejoin(false);
    let before = starts_again(&fake, 1).len();
    sleep(60 * MINUTE).await;
    assert_eq!(starts_again(&fake, 1).len(), before);
    assert_eq!(sessions.open(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_hidden_one_that_crashes_in_the_game_rejoins() {
    for (hidden, wanted) in [(true, true), (true, false), (false, true)] {
        let (sessions, fake, mut notices) = in_game(&[1], hidden).await;
        sessions.set_rejoin(wanted);
        sleep(3 * MINUTE).await;

        fake.end(1, Ok(())).await;
        sleep(10 * SECOND).await;

        // The person may have closed a window that was shown.
        let rejoins = hidden && wanted;
        let tries = usize::from(rejoins);
        assert_eq!(starts_again(&fake, 1), three_tries()[..tries]);
        assert_eq!(sessions.running().len(), tries);
        assert_eq!(all(&mut notices), []);
    }
}

#[tokio::test(start_paused = true)]
async fn one_that_ends_just_after_a_kick_by_the_game_goes() {
    for (code, tries) in [(KICKED_BY_THE_GAME, 0), (LOST, 1), (IDLE, 1)] {
        let (sessions, fake, _notices) = in_game(&[1], true).await;
        sessions.set_rejoin(true);
        fake.say(1, reason(Some(code), None)).await;
        sleep(SECOND).await;
        fake.end(1, Ok(())).await;
        sleep(10 * SECOND).await;
        assert_eq!(starts_again(&fake, 1).len(), tries, "{code}");
        assert_eq!(sessions.running().len(), tries);
    }
}

#[tokio::test(start_paused = true)]
async fn one_the_person_closes_never_rejoins() {
    let (sessions, fake, _notices) = in_game(&[1], true).await;
    sessions.set_rejoin(true);
    sleep(3 * MINUTE).await;
    sessions.close(1).await;
    sleep(MINUTE).await;
    assert_eq!(starts_again(&fake, 1), []);
    assert_eq!(sessions.running(), []);
}
