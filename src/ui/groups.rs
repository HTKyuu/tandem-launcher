//! The running accounts by server, and what is said about each.

use super::words::{accounts, clock};
use crate::app::snapshot::RunningAccount;
use crate::sessions::Phase;

/// Accounts in the same server, or a single one.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Stays the same as long as the group goes on, also with other accounts.
    pub key: u64,
    pub game_id: Option<String>,
    pub running: Vec<RunningAccount>,
}

/// Puts accounts with the same game ID together. The longest running one comes
/// first, but groups that were there `before` keep their place: the person may
/// just be aiming at a button, and an account's time begins again when its Roblox
/// opens. New ones get keys from `last_key` on.
pub fn groups(running: &[RunningAccount], before: &[Group], last_key: &mut u64) -> Vec<Group> {
    let mut now: Vec<Group> = Vec::new();
    for account in running {
        let id = &account.game_id;
        let same = now
            .iter_mut()
            .find(|group| id.is_some() && group.game_id == *id);
        match same {
            Some(group) => group.running.push(account.clone()),
            None => now.push(Group {
                key: 0,
                game_id: id.clone(),
                running: vec![account.clone()],
            }),
        }
    }

    // Which group goes on is decided by the game ID, and then by the accounts:
    // those that only now get their game ID.
    let same_server =
        |now: &Group, one: &Group| now.game_id.is_some() && now.game_id == one.game_id;
    let same_account = |now: &Group, one: &Group| {
        let has = |id: u64| one.running.iter().any(|account| account.user_id == id);
        now.running.iter().any(|account| has(account.user_id))
    };
    go_on_if(&mut now, before, same_server);
    go_on_if(&mut now, before, same_account);

    now.sort_by_key(|group| {
        let place = before.iter().position(|one| one.key == group.key);
        let since = group.running.iter().map(|account| account.since_ms).min();
        (place.unwrap_or(usize::MAX), since)
    });
    for group in now.iter_mut().filter(|group| group.key == 0) {
        *last_key += 1;
        group.key = *last_key;
    }
    now
}

fn go_on_if(now: &mut [Group], before: &[Group], is_same: impl Fn(&Group, &Group) -> bool) {
    for i in 0..now.len() {
        if now[i].key != 0 {
            continue;
        }
        let is_free = |one: &&Group| now.iter().all(|group| group.key != one.key);
        let mut earlier = before.iter().filter(is_free);
        if let Some(key) = earlier.find(|one| is_same(&now[i], one)).map(|one| one.key) {
            now[i].key = key;
        }
    }
}

/// What a group is called, the line below that, and what can be copied.
#[derive(Debug, PartialEq, Eq)]
pub struct Head {
    pub name: String,
    pub line: String,
    pub place_id: Option<u64>,
    pub game_id: Option<String>,
}

impl Group {
    pub fn head(&self, now_ms: u64) -> Head {
        let first = &self.running[0];
        let has = |phase: Phase| self.running.iter().any(|one| one.phase == phase);
        // It keeps the place it was in before.
        if has(Phase::InApp) {
            return Head {
                name: "Roblox".to_owned(),
                line: "Open, in no game".to_owned(),
                place_id: None,
                game_id: None,
            };
        }
        let head = |line: String, game_id: Option<String>| Head {
            name: game_of(first),
            line,
            place_id: first.place_id,
            game_id,
        };
        if has(Phase::InGame) {
            let count = self.running.iter().filter(|one| !is_out(one)).count();
            let line = match count {
                0 | 1 => accounts(1),
                _ => format!("{} in the same server", accounts(count)),
            };
            return head(line, self.game_id.clone());
        }
        if has(Phase::Verifying) {
            return head(NEEDS_VERIFICATION.to_owned(), None);
        }
        if has(Phase::Joining) {
            return head("Joining".to_owned(), None);
        }
        if has(Phase::Starting) {
            return head("Starting".to_owned(), None);
        }
        // Those that were kicked together all say the same.
        let mut lines: Vec<String> = Vec::new();
        for one in &self.running {
            let line = one
                .message
                .clone()
                .unwrap_or_else(|| status_of(one, now_ms));
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        // The messages of failed ones are whole sentences.
        let line = lines.join(", ").replace("., ", ". ");
        head(line, self.game_id.clone())
    }
}

const NEEDS_VERIFICATION: &str = "Needs verification";

/// The name of the game an account is in or goes to.
pub fn game_of(one: &RunningAccount) -> String {
    match (&one.game_name, one.place_id) {
        (Some(name), _) => name.clone(),
        (None, Some(place_id)) => format!("Place {place_id}"),
        (None, None) => "Roblox".to_owned(),
    }
}

/// It is in no game anymore, or never got there.
fn is_out(one: &RunningAccount) -> bool {
    matches!(
        one.phase,
        Phase::Failed | Phase::Kicked | Phase::Disconnected
    )
}

pub fn has_time(one: &RunningAccount) -> bool {
    matches!(one.phase, Phase::InGame | Phase::InApp)
}

/// It is on its way into a game.
pub fn is_coming(one: &RunningAccount) -> bool {
    matches!(one.phase, Phase::Starting | Phase::Joining)
}

pub fn status_of(one: &RunningAccount, now_ms: u64) -> String {
    let status = match one.phase {
        Phase::InGame | Phase::InApp => {
            let time = clock(now_ms.saturating_sub(one.since_ms));
            return match one.hidden {
                true => format!("Hidden · {time}"),
                false => time,
            };
        }
        // Without a game ID nobody knows whether it joined.
        Phase::Failed if one.game_id.is_none() => "Not joined yet",
        Phase::Failed => "Couldn't join",
        Phase::Kicked => "Kicked for idling",
        Phase::Disconnected => "Disconnected",
        Phase::Verifying => NEEDS_VERIFICATION,
        Phase::Joining => "Joining",
        Phase::Starting => "Starting",
    };
    status.to_owned()
}

/// Only its person can help it.
pub fn is_warning(one: &RunningAccount) -> bool {
    matches!(one.phase, Phase::Kicked | Phase::Verifying)
}

/// The line under the name of an account that is out or waits for its person. The
/// head says why one failed, in a whole sentence.
pub fn reason_of(one: &RunningAccount) -> Option<String> {
    match (one.phase, &one.message) {
        (Phase::Disconnected, Some(message)) => Some(format!("Disconnected: {message}")),
        (Phase::Disconnected | Phase::Kicked | Phase::Verifying, _) => Some(status_of(one, 0)),
        _ => None,
    }
}

/// How many accounts still need the room that is free now: their game doesn't load
/// yet.
pub fn need_room(running: &[RunningAccount]) -> usize {
    let waits = |one: &&RunningAccount| matches!(one.phase, Phase::Starting | Phase::Verifying);
    running.iter().filter(waits).count()
}

/// How many accounts open by themselves right now.
pub fn still_starting(running: &[RunningAccount]) -> usize {
    let starting = running.iter().filter(|one| one.phase == Phase::Starting);
    starting.count()
}

/// What the menus can do with an account now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Can {
    pub window: bool,
    pub restart: bool,
    pub rejoin: bool,
}

pub fn can(one: &RunningAccount, is_closing: bool) -> Can {
    // Also while it starts: Roblox may show something there that a person has to see.
    let window = !is_closing;
    // Nobody restarts what joins, or what has no place.
    let restart = window && !is_coming(one) && one.place_id.is_some();
    Can {
        window,
        restart,
        rejoin: restart && one.game_id.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(user_id: u64, game: Option<&str>, phase: Phase) -> RunningAccount {
        RunningAccount {
            user_id,
            place_id: Some(4820173365),
            game_id: game.map(str::to_owned),
            game_name: Some("Harbor Tycoon".to_owned()),
            phase,
            message: None,
            since_ms: 1000 * user_id,
            hidden: true,
        }
    }

    fn in_game(user_id: u64, game: &str) -> RunningAccount {
        account(user_id, Some(game), Phase::InGame)
    }

    fn users(groups: &[Group]) -> Vec<(u64, Vec<u64>)> {
        let users = |group: &Group| group.running.iter().map(|one| one.user_id).collect();
        groups
            .iter()
            .map(|group| (group.key, users(group)))
            .collect()
    }

    #[test]
    fn those_in_the_same_server_are_together_and_the_oldest_comes_first() {
        let running = [in_game(3, "b"), in_game(1, "a"), in_game(2, "b")];
        let groups = groups(&running, &[], &mut 0);
        assert_eq!(users(&groups), [(1, vec![1]), (2, vec![3, 2])]);
    }

    #[test]
    fn those_without_a_server_are_alone() {
        let running = [1, 2].map(|id| account(id, None, Phase::Starting));
        assert_eq!(groups(&running, &[], &mut 0).len(), 2);
    }

    #[test]
    fn groups_keep_their_place_and_their_key() {
        let mut last = 0;
        let before = groups(&[in_game(1, "a"), in_game(2, "b")], &[], &mut last);
        // The first one restarts, so its time begins again, and a third comes.
        let later = RunningAccount {
            since_ms: 90_000,
            ..in_game(1, "a")
        };
        let now = groups(
            &[in_game(3, "c"), later, in_game(2, "b")],
            &before,
            &mut last,
        );
        assert_eq!(users(&now), [(1, vec![1]), (2, vec![2]), (3, vec![3])]);
    }

    #[test]
    fn a_group_goes_on_when_its_account_gets_a_server() {
        let mut last = 0;
        let before = groups(&[account(1, None, Phase::Joining)], &[], &mut last);
        let now = groups(&[in_game(1, "a")], &before, &mut last);
        assert_eq!(users(&now), [(1, vec![1])]);
        // The one that joins its server comes into its card, and its own ends.
        let both = [in_game(1, "a"), account(2, None, Phase::Joining)];
        let before = groups(&both, &now, &mut last);
        let now = groups(&[in_game(1, "a"), in_game(2, "a")], &before, &mut last);
        assert_eq!(users(&now), [(1, vec![1, 2])]);
    }

    #[test]
    fn the_head_says_what_most_matters() {
        let head = |running: &[RunningAccount]| groups(running, &[], &mut 0)[0].head(0);
        let two = head(&[in_game(1, "a"), in_game(2, "a")]);
        assert_eq!(two.name, "Harbor Tycoon");
        assert_eq!(two.line, "2 accounts in the same server");
        assert_eq!(two.game_id.as_deref(), Some("a"));
        let one_left = [in_game(1, "a"), account(2, Some("a"), Phase::Kicked)];
        assert_eq!(head(&one_left).line, "1 account");
        let joining = head(&[account(1, Some("a"), Phase::Joining)]);
        assert_eq!((joining.line.as_str(), joining.game_id), ("Joining", None));
        let app = head(&[account(1, None, Phase::InApp)]);
        assert_eq!((app.name.as_str(), app.place_id), ("Roblox", None));
        let unnamed = RunningAccount {
            game_name: None,
            ..in_game(1, "a")
        };
        assert_eq!(head(&[unnamed]).name, "Place 4820173365");
    }

    #[test]
    fn the_head_joins_what_went_wrong_into_sentences() {
        let failed = |id: u64, message: &str| RunningAccount {
            message: Some(message.to_owned()),
            ..account(id, Some("a"), Phase::Failed)
        };
        let all = [
            failed(1, "Nova couldn't join the game."),
            failed(2, "Mika couldn't join the game."),
            account(3, Some("a"), Phase::Kicked),
            account(4, Some("a"), Phase::Kicked),
        ];
        let line = groups(&all, &[], &mut 0)[0].head(0).line;
        let sentences = "Nova couldn't join the game. Mika couldn't join the game.";
        assert_eq!(line, format!("{sentences} Kicked for idling"));
    }

    #[test]
    fn a_row_says_how_long_or_why_not() {
        let one = in_game(1, "a");
        assert_eq!(status_of(&one, 727_000), "Hidden · 12:06");
        let shown = RunningAccount {
            hidden: false,
            ..one
        };
        assert_eq!(status_of(&shown, 0), "0:00");
        assert_eq!(reason_of(&shown), None);
        let mut gone = account(1, Some("a"), Phase::Disconnected);
        assert_eq!(reason_of(&gone).unwrap(), "Disconnected");
        gone.message = Some("Server closed".to_owned());
        assert_eq!(reason_of(&gone).unwrap(), "Disconnected: Server closed");
        let unheard = account(1, None, Phase::Failed);
        assert_eq!(status_of(&unheard, 0), "Not joined yet");
    }

    #[test]
    fn a_menu_only_offers_what_works() {
        let all = |phase, game| {
            let Can {
                window,
                restart,
                rejoin,
            } = can(&account(1, game, phase), false);
            (window, restart, rejoin)
        };
        // Roblox may be open already and want something from the person.
        assert_eq!(all(Phase::Starting, None), (true, false, false));
        assert_eq!(all(Phase::Joining, Some("a")), (true, false, false));
        assert_eq!(all(Phase::InGame, Some("a")), (true, true, true));
        assert_eq!(all(Phase::Failed, None), (true, true, false));
        assert!(!can(&in_game(1, "a"), true).window);
    }
}
