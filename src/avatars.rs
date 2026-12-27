//! What accounts wear: Roblox's own free items. An account gets those it doesn't
//! have yet, and then wears them.
//!
//! Every account works for itself and at its own pace, like in `friends.rs`.
//!
//! Nothing here can cost anything: only items that Roblox itself gives away are
//! ever asked for, and the price that is agreed to is always 0.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until};

use crate::model::preset::ItemId;
use crate::pace::{GAP, Line, Pace, Problem, locked};
use crate::web::AccountError;

/// Something an account has just got can be missing for a moment.
const ARRIVING: Duration = Duration::from_secs(3);
const MOST_TRIES: u32 = 3;
pub const MOST_HATS: usize = 3;

/// The numbers Roblox has for the kinds of assets.
pub mod kind {
    pub const HAT: u16 = 8;
    pub const HEAD: u16 = 17;
    pub const FACE: u16 = 18;
    pub const HAIR: u16 = 41;
    pub const FACE_ACCESSORY: u16 = 42;
    pub const DYNAMIC_HEAD: u16 = 79;

    /// All that an avatar wears at the same time, one of each. Emotes and
    /// backgrounds aren't worn like that.
    pub fn is_worn(kind: u16) -> bool {
        matches!(kind, 2 | 8 | 11 | 12 | 17 | 18 | 27..=31 | 41..=48 | 50..=55 | 64..=72 | 76..=79)
    }

    pub fn is_clothing(kind: u16) -> bool {
        matches!(kind, 2 | 11 | 12 | 64..=69 | 72)
    }

    /// Which one lies above which, for what lies over the body. The same numbers as
    /// Roblox has in its own characters.
    pub fn order(kind: u16) -> Option<u8> {
        Some(match kind {
            // Eyelashes, eyebrows.
            77 => 1,
            76 => 2,
            // Pants, shorts, skirts, shoes.
            66 | 69 | 72 => 2,
            70 | 71 => 3,
            // T-shirts, shirts, sweaters, jackets.
            64 => 4,
            65 => 5,
            68 => 6,
            67 => 7,
            _ => return None,
        })
    }

    /// Whether the old kind of body can't have it.
    pub fn is_new(kind: u16) -> bool {
        matches!(kind, 48..=55 | 64..=79)
    }
}

/// Where an item stands on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Characters,
    Hair,
    Hats,
    Clothes,
    Shoes,
    Faces,
    More,
}

impl Group {
    /// Where things of this kind stand.
    pub fn of(kind: u16) -> Group {
        match kind {
            kind::HAIR => Group::Hair,
            kind::HAT => Group::Hats,
            70 | 71 => Group::Shoes,
            kind::HEAD | kind::FACE | kind::FACE_ACCESSORY | 76..=kind::DYNAMIC_HEAD => {
                Group::Faces
            }
            _ if kind::is_clothing(kind) => Group::Clothes,
            _ => Group::More,
        }
    }
}

/// A free item of Roblox.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: ItemId,
    pub name: String,
    pub picture: Option<String>,
    pub group: Group,
    pub assets: Vec<Asset>,
    /// Where Roblox has the body of a character.
    pub figure: Option<u64>,
    /// What it is sold by, also for nothing.
    pub collectible: String,
}

impl Item {
    /// Whether an avatar can only wear one of them. Up to three hats go together.
    pub fn replaces(&self, other: &Item) -> bool {
        if self.group != other.group || self.group == Group::Hats {
            return false;
        }
        let has = |kind| self.assets.iter().any(|mine| slot(mine.kind) == slot(kind));
        self.group == Group::Characters || other.assets.iter().any(|asset| has(asset.kind))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub id: u64,
    pub kind: u16,
    /// How it is worn, as Roblox has it.
    pub meta: Option<Value>,
}

impl Asset {
    pub fn new(id: u64, kind: u16) -> Asset {
        let meta =
            kind::order(kind).map(|order| json!({"order": order, "puffiness": 0.0, "version": 1}));
        Asset { id, kind, meta }
    }
}

/// What an account wears now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Avatar {
    /// The old kind of body, with six parts.
    pub is_r6: bool,
    pub assets: Vec<Asset>,
}

/// What stands below the clothes.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub scales: Value,
    /// None leaves them as they are.
    pub colors: Option<Value>,
}

impl Body {
    /// As every new account has it.
    fn usual() -> Body {
        Body {
            scales: json!({
                "height": 1.0, "width": 1.0, "head": 1.0,
                "depth": 1.0, "proportion": 0.0, "bodyType": 0.0,
            }),
            colors: None,
        }
    }
}

/// An item with all it takes to get and to wear it.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub id: ItemId,
    pub collectible: String,
    pub product: String,
    pub assets: Vec<Asset>,
    pub body: Option<Body>,
}

/// What accounts are to wear.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// What is in there later wins.
    pub pieces: Vec<Piece>,
    /// So many items were asked for that can't be had any more.
    pub gone: usize,
    /// Whether everything else comes off.
    pub is_all: bool,
}

/// All that an account wears in the end.
#[derive(Clone, Debug, PartialEq)]
struct Outfit {
    assets: Vec<Asset>,
    body: Option<Body>,
    /// The account still has the old kind of body and needs the new one.
    needs_r15: bool,
}

/// Roblox is told one after another.
#[derive(Clone, Copy, Debug)]
pub enum Step<'a> {
    NewBody,
    /// Everything that isn't in there comes off.
    Assets(&'a [Asset]),
    Scales(&'a Value),
    Colors(&'a Value),
    /// Draws a new picture. Roblox does it by itself too, only later.
    Picture,
}

/// What can only be worn once. Hats can be worn three times, but are swapped
/// together.
fn slot(kind: u16) -> u16 {
    match kind {
        kind::HEAD => kind::DYNAMIC_HEAD,
        kind => kind,
    }
}

/// Puts the new ones on and takes off what they take the place of.
fn dress(mut worn: Vec<Asset>, new: &[Asset]) -> Vec<Asset> {
    let has = |wanted: u16| new.iter().any(|asset| slot(asset.kind) == wanted);
    let has_head = has(kind::DYNAMIC_HEAD);
    worn.retain(|asset| {
        // A new head has its own face.
        let is_old_face = has_head && asset.kind == kind::FACE;
        !has(slot(asset.kind)) && !is_old_face
    });
    worn.extend(new.iter().cloned());
    worn
}

impl Look {
    /// `has` are the pieces the account has, and `missing` the assets that Roblox
    /// doesn't let it wear. What they would take the place of stays on.
    fn on(&self, avatar: &Avatar, has: &[&Piece], missing: &[u64]) -> Outfit {
        let can = |asset: &Asset| !missing.contains(&asset.id);
        let mut has: Vec<Piece> = has.iter().map(|&piece| piece.clone()).collect();
        has.iter_mut().for_each(|piece| piece.assets.retain(can));
        has.retain(|piece| !piece.assets.is_empty());
        if has.is_empty() {
            return Outfit {
                assets: avatar
                    .assets
                    .iter()
                    .filter(|one| can(one))
                    .cloned()
                    .collect(),
                body: None,
                needs_r15: false,
            };
        }
        let (mut assets, mut body) = match self.is_all {
            true => (Vec::new(), Some(Body::usual())),
            false => (avatar.assets.clone(), None),
        };
        let mut hats = Vec::new();
        for piece in &has {
            let (more, others): (Vec<_>, Vec<_>) = piece
                .assets
                .iter()
                .cloned()
                .partition(|asset| asset.kind == kind::HAT);
            // One of a character doesn't take the place of those picked with it.
            hats.extend(more);
            assets = dress(assets, &others);
            body = piece.body.clone().or(body);
        }
        // The ones that were picked come last.
        let extra = hats.len().saturating_sub(MOST_HATS);
        assets = dress(assets, &hats[extra..]);
        assets.retain(can);
        let is_new = |piece: &Piece| {
            piece.body.is_some() || piece.assets.iter().any(|asset| kind::is_new(asset.kind))
        };
        Outfit {
            assets,
            body,
            needs_r15: avatar.is_r6 && has.iter().any(is_new),
        }
    }
}

/// What it needs from Roblox and the launcher. None of the calls may be dropped
/// halfway.
pub trait Act: Send + Sync + 'static {
    fn avatar(&self, user_id: u64) -> impl Future<Output = Result<Avatar, AccountError>> + Send;
    /// Whether the account has the item already.
    fn owns(
        &self,
        user_id: u64,
        item: ItemId,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;
    /// Gets the item for the account, for nothing.
    fn take(
        &self,
        user_id: u64,
        piece: &Piece,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;
    /// Answers with those of the assets that the account can't wear. It may wear the
    /// others by then, or not.
    fn wear(
        &self,
        user_id: u64,
        step: Step<'_>,
    ) -> impl Future<Output = Result<Vec<u64>, AccountError>> + Send;
    fn tell(&self, notice: AvatarNotice) -> impl Future<Output = ()> + Send;
    /// These accounts look different now.
    fn changed(self: Arc<Self>, users: Vec<u64>);
}

/// What the person should know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarNotice {
    /// The account tries again after so many seconds.
    Limited(u64, u64),
    GaveUp(u64),
    LoginExpired(u64),
    HumanCheck(u64),
    NoConnection,
    Finished {
        changed: usize,
        accounts: usize,
        /// Whether some of the items are missing somewhere.
        has_gaps: bool,
    },
}

/// For the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dressing {
    pub running: bool,
    pub accounts: Vec<Progress>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub user_id: u64,
    /// So many of the items it has.
    pub items: usize,
    pub all: usize,
    /// It has got to its end, however well, and wasn't stopped before.
    pub is_done: bool,
    /// Whether it wears them.
    pub has_changed: bool,
    /// So long until its next request, if it waits because of Roblox.
    pub wait_ms: Option<u64>,
    pub problem: Option<Problem>,
}

/// What the window can start, stop and look at. One at a time.
#[derive(Default)]
pub struct Avatars(Mutex<Option<Arc<Run>>>);

struct Run {
    look: Look,
    state: Mutex<State>,
    line: Line,
    /// An account has left.
    left: watch::Sender<()>,
}

struct State {
    accounts: Vec<Progress>,
    waiting: HashMap<u64, Instant>,
    has_ended: bool,
}

/// How a request went in the end.
enum Went<T> {
    Well(T),
    Refused,
    /// The account doesn't go on.
    Over,
}

impl Avatars {
    /// Each account may be in it only once. Returns at once. False if it is still
    /// busy or there is nothing to do.
    pub fn start<A: Act>(&self, act: Arc<A>, users: &[u64], look: Look) -> bool {
        let mut current = locked(&self.0);
        let is_busy = current.as_ref().is_some_and(|run| !run.state().has_ended);
        if is_busy || users.is_empty() || look.pieces.is_empty() {
            return false;
        }
        let all = look.pieces.len() + look.gone;
        let progress = |&user_id: &u64| Progress {
            user_id,
            all,
            ..Progress::default()
        };
        let run = Arc::new(Run {
            look,
            state: Mutex::new(State {
                accounts: users.iter().map(progress).collect(),
                waiting: HashMap::new(),
                has_ended: false,
            }),
            line: Line::default(),
            left: watch::Sender::new(()),
        });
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
            state.accounts.retain(|one| one.user_id != user_id);
            state.waiting.remove(&user_id);
            drop(state);
            run.left.send_replace(());
        }
    }

    /// Also how it ended, until the next one starts.
    pub fn progress(&self) -> Dressing {
        let current = locked(&self.0).clone();
        let Some(run) = current else {
            return Dressing::default();
        };
        let state = run.state();
        let now = Instant::now();
        let progress = |one: &Progress| Progress {
            wait_ms: state
                .waiting
                .get(&one.user_id)
                .map(|until| (*until - now).as_millis() as u64),
            ..*one
        };
        Dressing {
            running: !state.has_ended,
            accounts: state.accounts.iter().map(progress).collect(),
        }
    }
}

impl Run {
    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.state)
    }

    fn update(&self, user_id: u64, change: impl FnOnce(&mut Progress)) {
        let mut state = self.state();
        let mut accounts = state.accounts.iter_mut();
        if let Some(one) = accounts.find(|one| one.user_id == user_id) {
            change(one);
        }
    }

    /// Nobody wants to hear of the account any more.
    fn is_over(&self, user_id: u64) -> bool {
        let is_there = |one: &Progress| one.user_id == user_id;
        self.line.is_stopped() || !self.state().accounts.iter().any(is_there)
    }

    async fn go<A: Act>(self: Arc<Self>, act: Arc<A>) {
        let accounts = self.state().accounts.clone();
        let mut workers = JoinSet::new();
        for Progress { user_id, .. } in accounts {
            let (run, act) = (self.clone(), act.clone());
            workers.spawn(async move {
                run.work(&*act, user_id).await;
                let is_stopped = run.line.is_stopped();
                run.update(user_id, |one| one.is_done = one.has_changed || !is_stopped);
            });
        }
        while workers.join_next().await.is_some() {}

        let accounts = {
            let mut state = self.state();
            state.has_ended = true;
            state.waiting.clear();
            state.accounts.clone()
        };
        let changed = accounts.iter().filter(|one| one.has_changed);
        let changed: Vec<u64> = changed.map(|one| one.user_id).collect();
        let notice = AvatarNotice::Finished {
            changed: changed.len(),
            accounts: accounts.len(),
            has_gaps: accounts
                .iter()
                .any(|one| one.has_changed && one.items < one.all),
        };
        if !changed.is_empty() {
            act.clone().changed(changed);
        }
        if !self.line.is_stopped() && !accounts.is_empty() {
            act.tell(notice).await;
        }
    }

    async fn work<A: Act>(&self, act: &A, user_id: u64) {
        let mut pace = Pace::default();
        let avatar = self.ask(act, user_id, &mut pace, || act.avatar(user_id));
        let avatar = match avatar.await {
            Went::Well(avatar) => avatar,
            // Without it all it wears would be lost.
            Went::Refused | Went::Over => return,
        };
        let mut has = Vec::new();
        let mut is_new = Vec::new();
        for piece in &self.look.pieces {
            let owns = self.ask(act, user_id, &mut pace, || act.owns(user_id, piece.id));
            let owns = match owns.await {
                Went::Well(owns) => owns,
                // Then taking it says so.
                Went::Refused => false,
                Went::Over => return,
            };
            if !owns {
                let take = self.ask(act, user_id, &mut pace, || act.take(user_id, piece));
                match take.await {
                    Went::Well(()) => is_new.extend(piece.assets.iter().map(|asset| asset.id)),
                    Went::Refused => continue,
                    Went::Over => return,
                }
            }
            has.push(piece);
            self.update(user_id, |one| one.items = has.len());
        }
        if has.is_empty() {
            return;
        }

        if self.look.on(&avatar, &has, &[]).needs_r15 {
            let step = self.ask(act, user_id, &mut pace, || act.wear(user_id, Step::NewBody));
            match step.await {
                Went::Well(_) => {}
                Went::Refused => return self.update(user_id, |one| one.items = 0),
                Went::Over => return,
            }
        }
        let worn = self.put_on(act, user_id, &mut pace, &avatar, &has, &is_new);
        let Some(missing) = worn.await else {
            return;
        };
        let is_whole = |piece: &&&Piece| {
            let mut assets = piece.assets.iter();
            !assets.any(|asset| missing.contains(&asset.id))
        };
        let items = has.iter().filter(is_whole).count();
        self.update(user_id, |one| {
            one.items = items;
            one.has_changed = true;
        });

        let body = self.look.on(&avatar, &has, &missing).body;
        let scales = body.as_ref().map(|body| Step::Scales(&body.scales));
        let colors = body.as_ref().and_then(|body| body.colors.as_ref());
        for step in [scales, colors.map(Step::Colors)].into_iter().flatten() {
            let step = self.ask(act, user_id, &mut pace, || act.wear(user_id, step));
            let went = step.await;
            if !matches!(went, Went::Well(_)) {
                // It wears all of it, but doesn't look as it should.
                self.update(user_id, |one| one.items = items.saturating_sub(1));
            }
            if matches!(went, Went::Over) {
                return;
            }
        }
        // It comes without this too, so nobody has to know if it doesn't work.
        if self.turn(user_id, &pace).await {
            let _ = act.wear(user_id, Step::Picture).await;
        }
    }

    /// Answers with the assets that the account can't wear. None if it wears nothing
    /// new. Then it has on what it had before, as far as Roblox allows it.
    async fn put_on<A: Act>(
        &self,
        act: &A,
        user_id: u64,
        pace: &mut Pace,
        avatar: &Avatar,
        has: &[&Piece],
        is_new: &[u64],
    ) -> Option<Vec<u64>> {
        let mut missing: Vec<u64> = Vec::new();
        for tries in 1..=2 * MOST_TRIES {
            let assets = self.look.on(avatar, has, &missing).assets;
            let step = Step::Assets(&assets);
            let wear = self.ask(act, user_id, pace, || act.wear(user_id, step));
            let more = match wear.await {
                Went::Well(more) => more,
                Went::Refused => break,
                Went::Over => return None,
            };
            if more.is_empty() {
                let mut assets = has.iter().flat_map(|piece| &piece.assets);
                if assets.any(|asset| !missing.contains(&asset.id)) {
                    return Some(missing);
                }
                self.update(user_id, |one| one.items = 0);
                return None;
            }
            if tries < MOST_TRIES && more.iter().any(|id| is_new.contains(id)) {
                pace.next = pace.next.max(Instant::now() + ARRIVING);
            } else {
                missing.extend(more);
            }
        }
        // Maybe something has come off by now.
        self.update(user_id, |one| one.items = 0);
        let step = Step::Assets(&avatar.assets);
        let _ = self
            .ask(act, user_id, pace, || act.wear(user_id, step))
            .await;
        None
    }

    /// Waits until the account may ask for something. False if it doesn't go on.
    async fn turn(&self, user_id: u64, pace: &Pace) -> bool {
        let mut left = self.left.subscribe();
        // The usual gap is nothing to look at.
        if pace.next > Instant::now() + GAP {
            self.state().waiting.insert(user_id, pace.next);
        }
        while Instant::now() < pace.next && !self.is_over(user_id) {
            tokio::select! {
                () = sleep_until(pace.next) => {}
                _ = left.changed() => {}
                () = self.line.stopped() => {}
            }
        }
        self.state().waiting.remove(&user_id);
        !self.is_over(user_id) && self.line.keep_apart().await && !self.is_over(user_id)
    }

    /// Asks Roblox for something as this account, again and again if that can help.
    async fn ask<A, T, F>(
        &self,
        act: &A,
        user_id: u64,
        pace: &mut Pace,
        call: impl Fn() -> F + Send,
    ) -> Went<T>
    where
        A: Act,
        F: Future<Output = Result<T, AccountError>> + Send,
    {
        loop {
            if !self.turn(user_id, pace).await {
                return Went::Over;
            }
            let result = call().await;
            if result.is_err() && self.is_over(user_id) {
                return Went::Over;
            }
            match result {
                Ok(value) => {
                    pace.went();
                    return Went::Well(value);
                }
                Err(AccountError::Refused) => {
                    pace.went();
                    return Went::Refused;
                }
                Err(AccountError::Limited(asked)) => {
                    let Some(wait) = pace.was_too_fast(asked) else {
                        let notice = AvatarNotice::GaveUp(user_id);
                        return self.give_up(act, user_id, Problem::Limited, notice).await;
                    };
                    if self.line.may_tell() {
                        act.tell(AvatarNotice::Limited(user_id, wait.as_secs()))
                            .await;
                    }
                }
                Err(AccountError::LoginExpired) => {
                    let notice = AvatarNotice::LoginExpired(user_id);
                    return self
                        .give_up(act, user_id, Problem::LoginExpired, notice)
                        .await;
                }
                Err(AccountError::HumanCheck) => {
                    let notice = AvatarNotice::HumanCheck(user_id);
                    return self
                        .give_up(act, user_id, Problem::HumanCheck, notice)
                        .await;
                }
                Err(AccountError::NoConnection) if pace.lost_connection() => {}
                Err(AccountError::NoConnection) => {
                    // The others would only find out the same.
                    if self.line.stop() {
                        act.tell(AvatarNotice::NoConnection).await;
                    }
                    return Went::Over;
                }
                Err(AccountError::Quitting) => {
                    self.line.stop();
                    return Went::Over;
                }
            }
        }
    }

    async fn give_up<A: Act, T>(
        &self,
        act: &A,
        user_id: u64,
        why: Problem,
        notice: AvatarNotice,
    ) -> Went<T> {
        self.update(user_id, |one| one.problem = Some(why));
        act.tell(notice).await;
        Went::Over
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};
    use tokio::time::sleep;

    fn asset(id: u64, kind: u16) -> Asset {
        Asset::new(id, kind)
    }

    /// Every asset has the number of its item, times ten and then counted.
    fn piece(id: u64, kinds: &[u16]) -> Piece {
        Piece {
            id: ItemId::Asset(id),
            collectible: format!("c{id}"),
            product: format!("p{id}"),
            assets: (id * 10..)
                .zip(kinds)
                .map(|(id, kind)| asset(id, *kind))
                .collect(),
            body: None,
        }
    }

    fn look(pieces: Vec<Piece>, is_all: bool) -> Look {
        Look {
            pieces,
            gone: 0,
            is_all,
        }
    }

    fn worn(look: &Look, avatar: &[(u64, u16)]) -> Outfit {
        let avatar = Avatar {
            is_r6: false,
            assets: avatar.iter().map(|&(id, kind)| asset(id, kind)).collect(),
        };
        look.on(&avatar, &look.pieces.iter().collect::<Vec<_>>(), &[])
    }

    fn ids(outfit: &Outfit) -> Vec<u64> {
        outfit.assets.iter().map(|asset| asset.id).collect()
    }

    #[test]
    fn a_part_takes_only_the_place_of_the_same_part() {
        // Hair, a shirt and pants are on, and other hair comes.
        let outfit = worn(
            &look(vec![piece(5, &[41])], false),
            &[(1, 41), (2, 11), (3, 12)],
        );
        assert_eq!(ids(&outfit), [2, 3, 50]);
        assert_eq!(outfit.body, None);
    }

    #[test]
    fn an_outfit_takes_everything_else_off() {
        let outfit = worn(
            &look(vec![piece(5, &[41])], true),
            &[(1, 41), (2, 11), (3, 12)],
        );
        assert_eq!(ids(&outfit), [50]);
        assert_eq!(outfit.body, Some(Body::usual()));
    }

    #[test]
    fn a_new_head_brings_its_own_face() {
        let on = [(1, kind::HEAD), (2, kind::FACE), (3, 78), (4, 76)];
        let outfit = worn(&look(vec![piece(5, &[79, 78])], false), &on);
        // The eyebrows stay, as the new head has none.
        assert_eq!(ids(&outfit), [4, 50, 51]);
    }

    #[test]
    fn hats_are_swapped_together_and_never_more_than_three() {
        let character = Piece {
            body: Some(Body::usual()),
            ..piece(1, &[27, 8, 41])
        };
        let hats = (2..=4).map(|id| piece(id, &[8]));
        let all: Vec<Piece> = [character].into_iter().chain(hats).collect();
        let on = [(7, 8), (8, 41), (9, 43)];
        assert_eq!(
            ids(&worn(&look(all.clone(), false), &on)),
            [9, 10, 12, 20, 30, 40]
        );
        let two = worn(&look(all[..3].to_vec(), false), &on);
        assert_eq!(ids(&two), [9, 10, 12, 11, 20, 30]);
    }

    #[test]
    fn what_is_picked_with_a_character_takes_the_place_of_its_part() {
        let character = Piece {
            body: Some(Body::usual()),
            ..piece(1, &[27, 41, 11])
        };
        let outfit = worn(&look(vec![character, piece(2, &[41])], false), &[(9, 12)]);
        assert_eq!(ids(&outfit), [9, 10, 12, 20]);
        assert_eq!(outfit.body, Some(Body::usual()));
    }

    #[test]
    fn only_what_needs_it_changes_the_kind_of_body() {
        let r6 = Avatar {
            is_r6: true,
            assets: Vec::new(),
        };
        for (kind, needs_r15) in [(11, false), (8, false), (41, false), (67, true), (79, true)] {
            let piece = piece(1, &[kind]);
            let outfit = look(vec![piece.clone()], false).on(&r6, &[&piece], &[]);
            assert_eq!(outfit.needs_r15, needs_r15, "{kind}");
        }
    }

    /// A Roblox that knows who has and wears what.
    #[derive(Default)]
    struct Fake(Mutex<World>);

    #[derive(Default)]
    struct World {
        has: HashSet<(u64, u64)>,
        wears: HashMap<u64, Vec<u64>>,
        /// So often something new is still missing.
        late: u32,
        /// Nobody gets this one.
        refused: Option<u64>,
        has_no_body: bool,
        worn_at: Vec<Instant>,
        /// Nobody can wear these.
        never: Vec<u64>,
        /// What the account gets instead for its next calls.
        errors: HashMap<u64, VecDeque<AccountError>>,
        always: HashMap<u64, AccountError>,
        calls: Vec<(u64, &'static str)>,
        told: Vec<AvatarNotice>,
        changed: Vec<u64>,
    }

    impl Fake {
        fn world(&self) -> MutexGuard<'_, World> {
            locked(&self.0)
        }

        fn called(&self, user_id: u64, what: &'static str) -> Result<(), AccountError> {
            let mut world = self.world();
            world.calls.push((user_id, what));
            if let Some(&error) = world.always.get(&user_id) {
                return Err(error);
            }
            let error = world.errors.get_mut(&user_id).and_then(VecDeque::pop_front);
            error.map_or(Ok(()), Err)
        }

        fn calls(&self, user_id: u64) -> Vec<&'static str> {
            let world = self.world();
            let mine = world.calls.iter().filter(|call| call.0 == user_id);
            mine.map(|call| call.1).collect()
        }

        fn fails(&self, user_id: u64, errors: &[AccountError]) {
            let errors = errors.iter().copied().collect();
            self.world().errors.insert(user_id, errors);
        }
    }

    impl Act for Fake {
        async fn avatar(&self, user_id: u64) -> Result<Avatar, AccountError> {
            self.called(user_id, "avatar")?;
            Ok(Avatar {
                is_r6: false,
                assets: vec![asset(1, 41), asset(2, 11)],
            })
        }

        async fn owns(&self, user_id: u64, item: ItemId) -> Result<bool, AccountError> {
            self.called(user_id, "owns")?;
            Ok(self.world().has.contains(&(user_id, item.number())))
        }

        async fn take(&self, user_id: u64, piece: &Piece) -> Result<(), AccountError> {
            self.called(user_id, "take")?;
            if self.world().refused == Some(piece.id.number()) {
                return Err(AccountError::Refused);
            }
            self.world().has.insert((user_id, piece.id.number()));
            Ok(())
        }

        async fn wear(&self, user_id: u64, step: Step<'_>) -> Result<Vec<u64>, AccountError> {
            let assets = match step {
                Step::Assets(assets) => assets,
                Step::Picture => {
                    self.called(user_id, "picture")?;
                    return Ok(Vec::new());
                }
                Step::NewBody | Step::Scales(_) | Step::Colors(_) => {
                    self.called(user_id, "body")?;
                    return match self.world().has_no_body {
                        true => Err(AccountError::Refused),
                        false => Ok(Vec::new()),
                    };
                }
            };
            self.called(user_id, "wear")?;
            let mut world = self.world();
            world.worn_at.push(Instant::now());
            let is_late = world.late > 0;
            world.late = world.late.saturating_sub(1);
            let is_missing = |id: &u64| world.never.contains(id) || is_late && *id >= 10;
            let ids = assets.iter().map(|asset| asset.id);
            let (missing, ids): (Vec<_>, Vec<_>) = ids.partition(is_missing);
            // The worst case: what is left is worn all the same.
            world.wears.insert(user_id, ids);
            Ok(missing)
        }

        async fn tell(&self, notice: AvatarNotice) {
            self.world().told.push(notice);
        }

        fn changed(self: Arc<Self>, users: Vec<u64>) {
            self.world().changed.extend(users);
        }
    }

    async fn end(avatars: &Avatars) {
        while avatars.progress().running {
            sleep(Duration::from_millis(50)).await;
        }
        // The last notice comes right after.
        sleep(Duration::from_millis(50)).await;
    }

    async fn run(fake: &Arc<Fake>, users: &[u64], look: Look) -> Dressing {
        let avatars = Avatars::default();
        assert!(avatars.start(fake.clone(), users, look));
        end(&avatars).await;
        avatars.progress()
    }

    fn hair_and_pants() -> Look {
        look(vec![piece(5, &[41]), piece(6, &[12])], false)
    }

    fn finished(changed: usize, accounts: usize, has_gaps: bool) -> AvatarNotice {
        AvatarNotice::Finished {
            changed,
            accounts,
            has_gaps,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_gets_what_it_doesnt_have_and_wears_it_all() {
        let fake = Arc::new(Fake::default());
        fake.world().has.insert((1, 5));
        let progress = run(&fake, &[1, 2], hair_and_pants()).await;

        assert_eq!(
            fake.calls(1),
            ["avatar", "owns", "owns", "take", "wear", "picture"]
        );
        assert_eq!(fake.calls(2).len(), 7);
        let world = fake.world();
        assert_eq!(world.wears[&1], [2, 50, 60]);
        assert_eq!(world.wears[&2], [2, 50, 60]);
        assert_eq!(world.told, [finished(2, 2, false)]);
        assert_eq!(world.changed, [1, 2]);
        let first = progress.accounts[0];
        assert_eq!((first.items, first.all), (2, 2));
        assert!(first.is_done && first.has_changed);
    }

    #[tokio::test(start_paused = true)]
    async fn something_new_can_be_missing_for_a_moment() {
        let fake = Arc::new(Fake::default());
        fake.world().late = 2;
        run(&fake, &[1], hair_and_pants()).await;

        assert_eq!(fake.world().wears[&1], [2, 50, 60]);
        assert_eq!(fake.world().told, [finished(1, 1, false)]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_rest_is_worn_without_what_doesnt_work_and_that_keeps_its_place() {
        for is_all in [false, true] {
            let fake = Arc::new(Fake::default());
            // The new hair. It has hair and a shirt on.
            fake.world().never = vec![50];
            let look = Look {
                is_all,
                ..hair_and_pants()
            };
            let progress = run(&fake, &[1], look).await;

            let expected: &[u64] = if is_all { &[60] } else { &[1, 2, 60] };
            assert_eq!(fake.world().wears[&1], expected);
            assert_eq!(progress.accounts[0].items, 1);
            assert_eq!(fake.world().told, [finished(1, 1, true)]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_that_can_wear_nothing_new_keeps_what_it_has() {
        for is_all in [false, true] {
            let fake = Arc::new(Fake::default());
            fake.world().never = vec![50, 60];
            let look = Look {
                is_all,
                ..hair_and_pants()
            };
            let progress = run(&fake, &[1], look).await;

            assert_eq!(fake.world().wears[&1], [1, 2]);
            assert!(progress.accounts[0].is_done && !progress.accounts[0].has_changed);
            assert_eq!(fake.world().told, [finished(0, 1, false)]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn clothes_count_even_if_the_body_stays_as_it_was() {
        let fake = Arc::new(Fake::default());
        fake.world().has_no_body = true;
        let look = Look {
            is_all: true,
            ..hair_and_pants()
        };
        let progress = run(&fake, &[1], look).await;

        assert_eq!(fake.world().wears[&1], [50, 60]);
        assert_eq!(progress.accounts[0].items, 1);
        assert_eq!(fake.world().told, [finished(1, 1, true)]);
        assert_eq!(fake.world().changed, [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_for_something_new_is_never_shorter_than_roblox_wants() {
        let fake = Arc::new(Fake::default());
        fake.world().late = 1;
        fake.fails(1, &[AccountError::Limited(None)]);
        run(&fake, &[1], look(vec![piece(5, &[41])], false)).await;

        let at = fake.world().worn_at.clone();
        assert!(at[1] - at[0] > ARRIVING, "{:?}", at[1] - at[0]);
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_waits_long_and_is_removed_holds_up_nobody() {
        let fake = Arc::new(Fake::default());
        let long = Duration::from_secs(600);
        fake.fails(1, &[AccountError::Limited(Some(long))]);
        let avatars = Avatars::default();
        assert!(avatars.start(fake.clone(), &[1, 2], hair_and_pants()));
        sleep(Duration::from_secs(30)).await;
        assert!(avatars.progress().running);
        avatars.leave(1);
        sleep(Duration::from_secs(1)).await;
        assert!(!avatars.progress().running);
        assert_eq!(fake.world().told.last(), Some(&finished(1, 1, false)));
    }

    #[tokio::test(start_paused = true)]
    async fn an_item_that_isnt_given_is_left_out() {
        let fake = Arc::new(Fake::default());
        fake.world().has.insert((1, 6));
        fake.world().refused = Some(5);
        let look = Look {
            gone: 1,
            ..hair_and_pants()
        };
        let progress = run(&fake, &[1], look).await;

        assert_eq!(fake.world().wears[&1], [1, 2, 60]);
        let one = progress.accounts[0];
        assert_eq!((one.items, one.all), (1, 3));
        assert_eq!(fake.world().told, [finished(1, 1, true)]);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_worn_if_what_is_on_isnt_known() {
        let fake = Arc::new(Fake::default());
        fake.fails(1, &[AccountError::Refused]);
        let progress = run(&fake, &[1], hair_and_pants()).await;

        assert_eq!(fake.calls(1), ["avatar"]);
        assert!(progress.accounts[0].is_done && !progress.accounts[0].has_changed);
        assert_eq!(fake.world().told, [finished(0, 1, false)]);
        assert!(fake.world().changed.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_that_cant_go_on_only_stops_itself() {
        let fake = Arc::new(Fake::default());
        fake.world().always.insert(1, AccountError::HumanCheck);
        fake.fails(2, &[AccountError::Limited(None)]);
        let progress = run(&fake, &[1, 2], hair_and_pants()).await;

        assert_eq!(progress.accounts[0].problem, Some(Problem::HumanCheck));
        assert!(!fake.world().wears.contains_key(&1));
        assert!(fake.world().wears.contains_key(&2));
        let mut told = fake.world().told.clone();
        assert_eq!(told.pop(), Some(finished(1, 2, false)));
        assert!(told.contains(&AvatarNotice::HumanCheck(1)));
        assert!(told.contains(&AvatarNotice::Limited(2, 15)));
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_connection_all_stop() {
        let fake = Arc::new(Fake::default());
        for user_id in 1..=3 {
            let error = AccountError::NoConnection;
            fake.world().always.insert(user_id, error);
        }
        run(&fake, &[1, 2, 3], hair_and_pants()).await;
        assert_eq!(fake.world().told, [AvatarNotice::NoConnection]);
    }

    #[tokio::test(start_paused = true)]
    async fn it_can_be_stopped_and_an_account_can_leave() {
        let fake = Arc::new(Fake::default());
        let avatars = Avatars::default();
        assert!(!avatars.start(fake.clone(), &[], hair_and_pants()));
        assert!(!avatars.start(fake.clone(), &[1], look(Vec::new(), true)));
        assert!(avatars.start(fake.clone(), &[1, 2], hair_and_pants()));
        assert!(!avatars.start(fake.clone(), &[1], hair_and_pants()));
        avatars.leave(2);
        sleep(Duration::from_secs(1)).await;
        avatars.stop();
        end(&avatars).await;

        assert!(!avatars.progress().accounts[0].is_done);
        assert!(fake.calls(2).is_empty());
        assert!(fake.world().wears.is_empty() && fake.world().told.is_empty());
        assert!(avatars.start(fake.clone(), &[1], hair_and_pants()));
        end(&avatars).await;
        assert!(fake.world().wears.contains_key(&1));
    }
}
