//! What the commands do. No window is needed here, so tests can run it.

use std::future::poll_fn;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use super::dressing::Known;
use super::notices;
use super::snapshot::{Names, RunningAccount, SavedSettings, Snapshot};
use crate::avatars::Avatars;
use crate::friends::Friends;
use crate::link::{Goal, parse_place};
use crate::log_view::{self, Hide, LogPart, Progress};
use crate::login::LoginError;
use crate::model::automation::Automation;
use crate::model::{Account, Game, Runtime, Saved, Secret, Settings, Windows};
use crate::platform::{ABILITIES, LockState, Permission, RuntimeState, folders};
use crate::requests::Requests;
use crate::sessions::{Notice, Notices, PlayError, Sessions, Starter};
use crate::storage::{Store, with_retries};
use crate::web::{Web, WebError};

/// The window gets the state at most once in this time.
const SEND_EVERY: Duration = Duration::from_millis(100);
/// How long to wait before a name is looked up again without a connection. The
/// last one repeats.
const LOOK_UP_AFTER: [Duration; 3] = if cfg!(test) {
    [Duration::from_millis(200); 3]
} else {
    [
        Duration::from_secs(5),
        Duration::from_secs(15),
        Duration::from_secs(60),
    ]
};

/// What the launcher needs from Windows, so that tests can replace it. All but
/// `lock` may block.
pub trait Computer: Send + Sync + 'static {
    fn lock(&self) -> watch::Receiver<LockState>;
    fn autostart(&self) -> bool;
    /// False if it didn't work.
    fn set_autostart(&self, on: bool) -> bool;
    /// Whether "Transparency effects" is on.
    fn windows_transparency(&self) -> bool;
    /// What the person still has to allow in the settings of the system.
    fn missing(&self) -> Vec<Permission>;
    /// What Roblox runs in. None where it runs by itself.
    fn runtime(&self) -> Option<RuntimeState>;
    /// What it should run in from now on.
    fn choose(&self, runtime: Runtime);
    /// Removes what only this account needed.
    fn forget(&self, user_id: u64);
}

pub struct Launcher<S, C> {
    pub(super) store: Arc<Store>,
    pub(super) web: Arc<Web>,
    pub(super) requests: Requests,
    pub(super) friends: Friends,
    pub(super) avatars: Avatars,
    pub(super) items: Known,
    sessions: Sessions<S>,
    computer: C,
    /// Changes when the store or something in Windows may have changed.
    changed: watch::Sender<()>,
    notices: mpsc::UnboundedSender<String>,
    names: Mutex<Names>,
    /// Held while accounts are listed as running or one is removed, so that
    /// none is removed that is just being started.
    one_at_a_time: tokio::sync::Mutex<()>,
    /// Held while settings are saved. It is given out in the order of asking.
    saving_settings: tokio::sync::Mutex<()>,
}

impl<S: Starter + 'static, C: Computer> Launcher<S, C> {
    /// What the person should read goes to `notices`.
    pub fn new(
        store: Arc<Store>,
        web: Arc<Web>,
        starter: S,
        computer: C,
        requests: Requests,
        notices: mpsc::UnboundedSender<String>,
    ) -> Arc<Launcher<S, C>> {
        let sessions = Sessions::new(starter);
        let settings = store.saved().settings;
        apply(&sessions, &settings);
        computer.choose(settings.runtime);
        Arc::new(Launcher {
            store,
            web,
            requests,
            friends: Friends::default(),
            avatars: Avatars::default(),
            items: Known::default(),
            sessions,
            computer,
            changed: watch::Sender::new(()),
            notices,
            names: Mutex::default(),
            one_at_a_time: tokio::sync::Mutex::default(),
            saving_settings: tokio::sync::Mutex::default(),
        })
    }

    /// None if making it panicked.
    pub async fn snapshot(self: &Arc<Self>) -> Option<Snapshot> {
        let this = self.clone();
        let made = spawn_blocking(move || {
            let (saved, revision) = this.store.saved_and_revision();
            let running = this.sessions.running().into_iter();
            let names = locked(&this.names);
            let running = running
                .map(|running| RunningAccount::new(running, &saved, &names))
                .collect();
            drop(names);
            Snapshot {
                accounts: saved.accounts,
                games: saved.games,
                settings: saved.settings,
                revision,
                autostart: this.computer.autostart(),
                windows_transparency: this.computer.windows_transparency(),
                missing: this.computer.missing(),
                runtime: this.computer.runtime(),
                lock: *this.computer.lock().borrow(),
                running,
                automations: this.sessions.automations(),
            }
        });
        made.await.ok()
    }

    /// Sends the state again, because something may have changed that nobody
    /// tells the launcher, like whether it starts with Windows.
    pub fn check_again(&self) {
        self.changed.send_replace(());
    }

    /// Sends the state now and after every change from now on. Never ends.
    pub fn send_states(
        self: &Arc<Self>,
        send: impl Fn(Snapshot) + Send + 'static,
    ) -> impl Future<Output = ()> + Send + 'static {
        let this = self.clone();
        let mut changed = this.changed.subscribe();
        let mut running = this.sessions.changes();
        let mut lock = this.computer.lock();
        async move {
            loop {
                // Without one the next change brings a new one.
                if let Some(state) = this.snapshot().await {
                    this.look_up_names(&state);
                    send(state);
                }
                sleep(SEND_EVERY).await;
                // Also returns at once for changes since the snapshot began.
                // `changed` never closes, because `this` has its sender.
                tokio::select! {
                    Ok(()) = changed.changed() => {}
                    Ok(()) = running.changed() => {}
                    Ok(()) = lock.changed() => {}
                }
            }
        }
    }

    /// Finds out what running games are called that aren't saved, each once.
    fn look_up_names(self: &Arc<Self>, state: &Snapshot) {
        let unnamed = state.running.iter().filter(|r| r.game_name.is_none());
        for place_id in unnamed.filter_map(|running| running.place_id) {
            if locked(&self.names).contains_key(&place_id) {
                continue;
            }
            locked(&self.names).insert(place_id, None);
            let this = self.clone();
            tokio::spawn(async move { this.look_up_name(place_id).await });
        }
    }

    /// Without a connection it tries again as long as the game is running.
    async fn look_up_name(&self, place_id: u64) {
        let mut tries = 0;
        loop {
            match self.web.game(place_id).await {
                Ok(game) => {
                    locked(&self.names).insert(place_id, Some(game.name));
                    return self.check_again();
                }
                Err(WebError::NoConnection) => {}
                // Roblox would only say the same again.
                Err(_) => return,
            }
            sleep(LOOK_UP_AFTER[tries]).await;
            tries = (tries + 1).min(LOOK_UP_AFTER.len() - 1);
            let running = self.sessions.running();
            if !running.iter().any(|r| r.place_id == Some(place_id)) {
                // It is looked up when it runs again.
                locked(&self.names).remove(&place_id);
                return;
            }
        }
    }

    /// Asks Roblox for the names and pictures there are now, and whether the
    /// logins still work.
    pub async fn refresh(self: &Arc<Self>) {
        // Once at the start, not for every account.
        self.is_locked().await;
        let saved = self.on_store(Store::saved).await;
        let users: Vec<u64> = saved.accounts.iter().map(|a| a.user_id).collect();
        let logins = async {
            for &user_id in &users {
                self.refresh_login(user_id).await;
            }
        };
        let games = async {
            for game in &saved.games {
                self.refresh_game(game.place_id).await;
            }
        };
        tokio::join!(logins, games, self.refresh_avatars(&users));
    }

    /// Whether the system keeps the logins from the app. Then a notice says so.
    pub(super) async fn is_locked(&self) -> bool {
        let is_locked = self.on_store(Store::is_locked).await;
        if is_locked {
            self.tell(notices::LOGINS_LOCKED);
        }
        is_locked
    }

    /// Never drop this halfway: Roblox may just be replacing the session.
    async fn refresh_login(&self, user_id: u64) {
        let Some(_under_way) = self.requests.begin() else {
            return;
        };
        let Some(mut session) = self.on_store(move |store| store.session(user_id)).await else {
            let expire = |account: &mut Account| account.needs_login = true;
            return self.update_login(user_id, None, expire).await;
        };
        let reply = self.web.who_am_i(&session).await;
        if !self.renew(user_id, &mut session, reply.new_session).await {
            return;
        }
        match reply.value {
            Ok(found) if found.user_id == user_id => {
                let update = move |account: &mut Account| {
                    account.name = found.name.clone();
                    account.display_name = found.display_name.clone();
                    account.needs_login = false;
                };
                self.update_login(user_id, Some(session), update).await;
            }
            Err(WebError::LoginExpired) => {
                let expire = |account: &mut Account| account.needs_login = true;
                self.update_login(user_id, Some(session), expire).await;
            }
            _ => {}
        }
    }

    /// Saves the session that came in place of the account's one, if any did. False
    /// if the person logged in again or removed the account.
    pub(super) async fn renew(
        &self,
        user_id: u64,
        session: &mut Secret,
        renewed: Option<Secret>,
    ) -> bool {
        let Some(renewed) = renewed else {
            return true;
        };
        let (old, new) = (session.clone(), renewed.clone());
        let save = move |store: &Store| with_retries(|| store.renew_session(user_id, &old, &new));
        match self.on_store(save).await {
            Ok(true) => *session = renewed,
            Ok(false) => return false,
            Err(_) => {
                let name = self.name_of(user_id).await;
                self.tell(notices::login_not_saved(&name));
            }
        }
        true
    }

    /// What is new in the log of an account since `from`. None if the person can't
    /// see logs, or if there is none.
    pub async fn read_log(
        self: &Arc<Self>,
        path: PathBuf,
        from: Option<Progress>,
        everything: bool,
    ) -> Option<LogPart> {
        let this = self.clone();
        let read = move || {
            let saved = this.store.saved();
            if !saved.settings.developer_mode {
                return None;
            }
            let home = folders::home();
            let hide = Hide::new(home.as_deref(), names_to_hide(&saved));
            let game = |place_id| {
                let game = saved.games.iter().find(|game| game.place_id == place_id);
                game.map(|game| game.name.clone())
                    .or_else(|| locked(&this.names).get(&place_id)?.clone())
            };
            // It may not be there yet.
            log_view::read(&path, from, everything, &hide, game).ok()
        };
        spawn_blocking(read).await.ok()?
    }

    /// How the notices call the account.
    pub(super) async fn name_of(&self, user_id: u64) -> String {
        let saved = self.on_store(Store::saved).await;
        notices::name_of(&saved, user_id).to_string()
    }

    /// Changes the account, but only while that is still its session.
    pub(super) async fn update_login(
        &self,
        user_id: u64,
        session: Option<Secret>,
        f: impl Fn(&mut Account) + Send + 'static,
    ) {
        let update = move |saved: &mut Saved| {
            let mut accounts = saved.accounts.iter_mut();
            if let Some(account) = accounts.find(|a| a.user_id == user_id) {
                f(account);
            }
        };
        self.on_store(move |store| {
            if would_change(store, &update) {
                // The person did nothing that could get lost, and the next
                // start tries it again.
                let _ = store.update_if_session(user_id, session.as_ref(), update);
            }
        })
        .await;
        self.check_again();
    }

    pub(super) async fn refresh_avatars(&self, users: &[u64]) {
        let Ok(avatars) = self.web.avatars(users).await else {
            return;
        };
        self.update_quietly(move |saved| {
            for account in &mut saved.accounts {
                if let Some(avatar) = avatars.get(&account.user_id) {
                    account.avatar_url = Some(avatar.clone());
                }
            }
        })
        .await;
    }

    async fn refresh_game(&self, place_id: u64) {
        let Ok(found) = self.web.game(place_id).await else {
            return;
        };
        // Does nothing if the person removed the game meanwhile.
        self.update_quietly(move |saved| {
            update_game(saved, &found);
        })
        .await;
    }

    /// Saves what the person didn't ask for, so a failure isn't told.
    async fn update_quietly(&self, f: impl Fn(&mut Saved) + Send + 'static) {
        self.on_store(move |store| {
            if would_change(store, &f) {
                let _ = store.update(f);
            }
        })
        .await;
        self.check_again();
    }

    /// Goes on after the login window has closed.
    pub async fn login_ended(self: &Arc<Self>, result: Result<Option<Account>, LoginError>) {
        self.check_again();
        match result {
            Ok(Some(account)) => {
                // A new account has no picture yet.
                let this = self.clone();
                tokio::spawn(async move { this.refresh_avatars(&[account.user_id]).await });
            }
            Ok(None) => {}
            Err(error) => self.tell(notices::of_login(&error)),
        }
    }

    pub async fn remove_account(self: &Arc<Self>, user_id: u64) {
        let _one_at_a_time = self.one_at_a_time.lock().await;
        if self.is_running(user_id) {
            let saved = self.on_store(Store::saved).await;
            self.tell(notices::close_first(&notices::name_of(&saved, user_id)));
            return;
        }
        self.friends.leave(user_id);
        self.avatars.leave(user_id);
        self.save(move |store| store.forget(user_id)).await;
        let this = self.clone();
        blocking(move || this.computer.forget(user_id)).await;
        apply(&self.sessions, &self.on_store(Store::saved).await.settings);
    }

    /// False if the game wasn't saved. The notice says why.
    pub async fn add_game(&self, text: &str) -> bool {
        let place_id = match parse_place(text) {
            Ok(Some(place_id)) => place_id,
            Ok(None) => {
                self.tell(notices::NOT_A_PLACE);
                return false;
            }
            Err(error) => {
                self.tell(notices::of_place(error));
                return false;
            }
        };
        let game = match self.web.game(place_id).await {
            Ok(game) => game,
            Err(error) => {
                self.tell(notices::of_game(error));
                return false;
            }
        };
        self.save(move |store| {
            store.update(|saved| {
                if !update_game(saved, &game) {
                    saved.games.push(game);
                }
            })
        })
        .await
    }

    pub async fn remove_game(&self, place_id: u64) {
        let remove = move |saved: &mut Saved| {
            saved.games.retain(|game| game.place_id != place_id);
            // Its servers are gone too.
            if saved.settings.last_place == Some(place_id) {
                saved.settings.last_server = None;
            }
        };
        self.save(move |store| store.update(remove)).await;
    }

    /// Saves all but `last_place` and `last_server`: they are what `play` was last
    /// asked for, and the window may not know them yet. Returns what is saved then: the old ones if
    /// that failed.
    pub async fn save_settings(&self, settings: Settings) -> SavedSettings {
        let _in_order = self.saving_settings.lock().await;
        self.save(move |store| {
            store.update(|saved| {
                let with_known = |automation: &Automation| Automation {
                    users: known(saved, &automation.users),
                    ..automation.clone()
                };
                saved.settings = Settings {
                    selected: known(saved, &settings.selected),
                    automations: settings.automations.iter().map(with_known).collect(),
                    last_place: saved.settings.last_place,
                    last_server: saved.settings.last_server,
                    ..settings
                };
            })
        })
        .await;
        let (saved, revision) = self.on_store(Store::saved_and_revision).await;
        apply(&self.sessions, &saved.settings);
        self.computer.choose(saved.settings.runtime);
        SavedSettings {
            settings: saved.settings,
            revision,
        }
    }

    pub async fn set_autostart(self: &Arc<Self>, on: bool) {
        let this = self.clone();
        if !blocking(move || this.computer.set_autostart(on)).await {
            self.tell(notices::NOT_SAVED);
        }
        self.check_again();
    }

    /// Sorts the accounts like this. Those that aren't in it stay in their order
    /// at the end.
    pub async fn order_accounts(&self, users: Vec<u64>) {
        let place = move |account: &Account| {
            let place = users.iter().position(|&user_id| user_id == account.user_id);
            place.unwrap_or(users.len())
        };
        // Keeps the order of those with the same place.
        let sort = |saved: &mut Saved| saved.accounts.sort_by_key(place);
        self.save(move |store| store.update(sort)).await;
    }

    /// Hides the windows of running accounts or shows them again. Not while the
    /// app is quitting, which puts them all back.
    pub fn set_hidden(&self, users: &[u64], hidden: bool) {
        if self.requests.is_closed() {
            return;
        }
        self.sessions.set_hidden(users, hidden);
    }

    /// From now on nothing new begins. False if that was so already.
    pub fn begin_to_quit(&self) -> bool {
        // First, or a waiting rejoin could still close a Roblox that then can't be
        // opened again.
        self.sessions.begin_to_quit();
        self.friends.stop();
        self.avatars.stop();
        self.requests.close()
    }

    /// Closes every Roblox that was opened here, and nothing else.
    pub async fn close_all(&self) {
        self.sessions.close_all().await;
    }

    /// Puts every hidden window back on the taskbar and returns once that is done.
    pub async fn put_back_hidden(&self) {
        self.sessions.put_back_hidden().await;
    }

    /// Hides and shows the windows. Never ends.
    pub fn watch_windows(&self) -> impl Future<Output = ()> + Send + 'static {
        self.sessions.watch_windows()
    }

    /// Sees to the automations. Never ends.
    pub fn watch_automations(&self) -> impl Future<Output = ()> + Send + 'static {
        self.sessions.watch_automations()
    }

    /// Starts the accounts. Returns once they are listed as running; the rest
    /// goes on by itself. False if the private server is gone or Roblox was open
    /// before. The notice says why. Also false, without one, if the app is
    /// quitting.
    pub async fn play(
        self: &Arc<Self>,
        users: &[u64],
        place_id: u64,
        server_id: Option<u64>,
    ) -> bool {
        if self.requests.is_closed() {
            return false;
        }
        if *self.computer.lock().borrow() == LockState::Busy {
            self.tell(notices::CLOSE_ROBLOX_FIRST);
            return false;
        }
        if self.is_locked().await {
            return false;
        }

        let _one_at_a_time = self.one_at_a_time.lock().await;
        let saved = self.on_store(Store::saved).await;
        let Some(goal) = goal_of(&saved, place_id, server_id) else {
            self.tell(notices::SERVER_GONE);
            return false;
        };
        let selected = known(&saved, users);
        if selected.is_empty() {
            return true;
        }
        if let Some(reason) = self.is_one_too_many(&selected).await {
            self.tell(reason);
            return false;
        }
        let users = selected.clone();
        self.save(move |store| {
            store.update(|saved| {
                saved.settings.selected = selected;
                saved.settings.last_place = Some(place_id);
                saved.settings.last_server = server_id;
            })
        })
        .await;

        let sender = self.notices_of_play();
        let this = self.clone();
        let same_server = saved.settings.same_server;
        let shown = shown(&saved, &users);
        let mut play = Box::pin(async move {
            let sessions = &this.sessions;
            sessions
                .play(&users, goal, same_server, &shown, sender)
                .await;
        });
        // The first step lists the accounts. The rest is a task of its own, so
        // that nothing breaks it off.
        if poll_fn(|cx| Poll::Ready(play.as_mut().poll(cx)))
            .await
            .is_pending()
        {
            tokio::spawn(play);
        }
        true
    }

    /// Why these can't all be open, together with those that are.
    async fn is_one_too_many(self: &Arc<Self>, users: &[u64]) -> Option<&'static str> {
        let this = self.clone();
        let state = blocking(move || this.computer.runtime()).await?;
        let others = self.sessions.open_users().into_iter();
        let others = others.filter(|user_id| !users.contains(user_id)).count();
        state.only_one.filter(|_| users.len() + others > 1)
    }

    /// Closes running accounts and starts them again, in the same server or in the
    /// same place on any server. Returns at once. Not while the app is quitting.
    pub fn rejoin(self: &Arc<Self>, users: &[u64], same_server: bool) {
        if self.requests.is_closed() {
            return;
        }
        let notices = self.notices_of_play();
        self.sessions.rejoin(users, same_server, notices);
    }

    pub async fn close_running(&self, user_id: u64) {
        self.sessions.close(user_id).await;
    }

    /// How many accounts start or have a Roblox that is open. One that is only
    /// listed as kicked doesn't count.
    pub fn running(&self) -> usize {
        self.sessions.open()
    }

    /// The accounts that start or run, in the order of starting.
    pub fn running_users(&self) -> Vec<u64> {
        let running = self.sessions.running().into_iter();
        running.map(|running| running.user_id).collect()
    }

    fn is_running(&self, user_id: u64) -> bool {
        let running = self.sessions.running();
        running.iter().any(|running| running.user_id == user_id)
    }

    pub(super) fn tell(&self, text: impl Into<String>) {
        // Fails only if nobody listens.
        let _ = self.notices.send(text.into());
    }

    /// For one play or one rejoin.
    fn notices_of_play(self: &Arc<Self>) -> Notices {
        let (sender, notices) = mpsc::unbounded_channel();
        tokio::spawn(self.clone().tell_of_play(notices));
        sender
    }

    /// Passes on the notices of one play, until all its clients are gone.
    async fn tell_of_play(self: Arc<Self>, mut notices: mpsc::UnboundedReceiver<Notice>) {
        let mut told = Vec::new();
        while let Some(notice) = notices.recv().await {
            if let Some(once) = once_per_play(notice) {
                if told.contains(&once) {
                    continue;
                }
                told.push(once);
            }
            let saved = self.on_store(Store::saved).await;
            let name = user_of(notice).map(|user_id| notices::name_of(&saved, user_id));
            self.tell(notices::of_play(notice, &name.unwrap_or_default()));
        }
    }

    /// Saves what the person changed. If that fails it says so and is false.
    pub(super) async fn save(
        &self,
        f: impl FnOnce(&Store) -> io::Result<()> + Send + 'static,
    ) -> bool {
        let saved = self.on_store(f).await.is_ok();
        if !saved {
            self.tell(notices::NOT_SAVED);
        }
        self.check_again();
        saved
    }

    /// The store waits for the disk, so it may not be used on the async threads.
    pub(super) async fn on_store<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Store) -> T + Send + 'static,
    ) -> T {
        let store = self.store.clone();
        blocking(move || f(&store)).await
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    spawn_blocking(f).await.expect("it doesn't panic")
}

/// In streamer mode, with what stands in their place.
pub(super) fn names_to_hide(saved: &Saved) -> Vec<(String, String)> {
    if !saved.settings.streamer_mode {
        return Vec::new();
    }
    let of = |account: &Account| {
        let hidden = |name: &String| (name.clone(), notices::first_letter(name));
        let id = (account.user_id.to_string(), "...".to_string());
        [hidden(&account.display_name), hidden(&account.name), id]
    };
    saved.accounts.iter().flat_map(of).collect()
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Those of the accounts that are saved, each once.
pub(super) fn known(saved: &Saved, users: &[u64]) -> Vec<u64> {
    let mut known = Vec::new();
    for &user_id in users {
        let is_saved = saved.accounts.iter().any(|a| a.user_id == user_id);
        if is_saved && !known.contains(&user_id) {
            known.push(user_id);
        }
    }
    known
}

/// Those of the accounts whose windows aren't hidden when they start now.
fn shown(saved: &Saved, users: &[u64]) -> Vec<u64> {
    match saved.settings.windows {
        Windows::HideAll => Vec::new(),
        Windows::OnlyMain => saved.accounts.iter().take(1).map(|a| a.user_id).collect(),
        Windows::ShowAll => users.to_vec(),
    }
}

/// The account the notice is about.
fn user_of(notice: Notice) -> Option<u64> {
    match notice {
        Notice::AlreadyRunning(user_id)
        | Notice::CloseFirst(user_id)
        | Notice::Failed(user_id, _)
        | Notice::LoginNotSaved(user_id)
        | Notice::Verify { user_id, .. }
        | Notice::RejoinFailed(user_id)
        | Notice::OtherAccount(user_id)
        | Notice::First(user_id, _)
        | Notice::NotClosed(user_id) => Some(user_id),
        Notice::MaybeDifferentServers | Notice::Limited(_) => None,
    }
}

/// What a play tells only once, None if it may repeat it. Those that fit all
/// accounts come without theirs.
fn once_per_play(notice: Notice) -> Option<Notice> {
    match notice {
        Notice::Failed(
            _,
            error @ (PlayError::LoginsLocked
            | PlayError::NoConnection
            | PlayError::NotInstalled
            | PlayError::Other),
        ) => Some(Notice::Failed(0, error)),
        Notice::MaybeDifferentServers | Notice::LoginNotSaved(_) => Some(notice),
        Notice::Failed(
            _,
            PlayError::LoginExpired
            | PlayError::TooManyRequests
            | PlayError::TimedOut
            | PlayError::Because(_),
        )
        | Notice::AlreadyRunning(_)
        | Notice::CloseFirst(_)
        | Notice::Limited(_)
        | Notice::Verify { .. }
        | Notice::RejoinFailed(_)
        | Notice::OtherAccount(_)
        | Notice::First(..)
        | Notice::NotClosed(_) => None,
    }
}

/// Puts in what Roblox says about a saved game. False if it isn't saved.
fn update_game(saved: &mut Saved, found: &Game) -> bool {
    let mut games = saved.games.iter_mut();
    let Some(game) = games.find(|game| game.place_id == found.place_id) else {
        return false;
    };
    let servers = std::mem::take(&mut game.servers);
    // Roblox doesn't always have the picture ready.
    let icon_url = found.icon_url.clone().or(game.icon_url.take());
    *game = Game {
        icon_url,
        servers,
        ..found.clone()
    };
    true
}

/// Where to go for this game and private server. None if that isn't saved.
fn goal_of(saved: &Saved, place_id: u64, server_id: Option<u64>) -> Option<Goal> {
    let Some(server_id) = server_id else {
        return Some(Some(place_id).into());
    };
    let game = saved.games.iter().find(|game| game.place_id == place_id)?;
    let server = game.servers.iter().find(|server| server.id == server_id)?;
    Some(Goal {
        place_id: Some(server.place_id),
        link_code: Some(Secret::new(&server.link_code)),
    })
}

/// Spares the disk a write that changes nothing.
fn would_change(store: &Store, f: impl Fn(&mut Saved)) -> bool {
    let saved = store.saved();
    let mut next = saved.clone();
    f(&mut next);
    next != saved
}

/// What of the settings also counts for the accounts that run.
fn apply<S: Starter + 'static>(sessions: &Sessions<S>, settings: &Settings) {
    sessions.set_rejoin(settings.rejoin);
    sessions.set_automations(settings.automations.clone());
    let ram_limit = settings.ram_limit.filter(|_| ABILITIES.ram_limit);
    let ram_limit = ram_limit.map(|mb| u64::from(mb) * 1024 * 1024);
    sessions.set_ram_limit(ram_limit);
    sessions.set_one_core(settings.one_core && ABILITIES.one_core);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::{fs, thread};

    use serde_json::json;
    use tempfile::{TempDir, tempdir};
    use tokio::sync::oneshot;
    use wiremock::matchers::{header, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::log_reader::LogEvent;
    use crate::model::Server;
    use crate::platform::{NO_ROBLOX, Press};
    use crate::sessions::{Action, Phase, Route, Started};

    const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE-THIS.--fake-test-cookie-1234567890";
    const WHO: &str = "/v1/users/authenticated";
    const GAME_ID: &str = "0a1b2c3d-4e5f-6789-abcd-000000000001";
    /// How long the fake takes to open Roblox.
    const OPENING: Duration = Duration::from_secs(3);

    #[derive(Clone, Default)]
    struct FakeRoblox(Arc<Mutex<Clients>>);

    #[derive(Default)]
    struct Clients {
        errors: HashMap<u64, PlayError>,
        /// Roblox renews the logins, and they can't be saved.
        loses_logins: bool,
        /// The accounts that were started, and with which place.
        starts: Vec<(u64, Option<u64>)>,
        open: HashMap<u64, Client>,
        /// The accounts whose clients were told to hide or show their windows.
        acts: Vec<(u64, Action)>,
        /// Those whose windows are hidden now.
        hidden: HashSet<u64>,
    }

    struct Client {
        events: mpsc::Sender<LogEvent>,
        ended: oneshot::Sender<Result<(), PlayError>>,
        _updating: watch::Sender<bool>,
    }

    impl Starter for FakeRoblox {
        async fn start(
            &self,
            user_id: u64,
            route: Route,
            notices: &Notices,
        ) -> Result<Option<Started>, PlayError> {
            let target = route().unwrap();
            if locked(&self.0).loses_logins {
                // Twice, as if an update made it start again.
                for _ in 0..2 {
                    notices.send(Notice::LoginNotSaved(user_id)).unwrap();
                }
            }
            sleep(OPENING).await;
            let mut clients = locked(&self.0);
            clients.starts.push((user_id, target.place_id));
            if let Some(&error) = clients.errors.get(&user_id) {
                return Err(error);
            }
            let (sender, events) = mpsc::channel(8);
            let (end, ended) = oneshot::channel();
            let (update, updating) = watch::channel(false);
            let client = Client {
                events: sender,
                ended: end,
                _updating: update,
            };
            clients.open.insert(user_id, client);
            Ok(Some(Started {
                handle: user_id,
                events,
                ended,
                updating,
            }))
        }

        async fn close(&self, handle: u64) {
            locked(&self.0).open.remove(&handle);
        }

        async fn act(&self, handle: u64, action: Action) {
            let mut clients = locked(&self.0);
            clients.acts.push((handle, action));
            match action {
                Action::Hide => clients.hidden.insert(handle),
                Action::Show | Action::PutBack => clients.hidden.remove(&handle),
                Action::Trim { .. } | Action::LimitRam(_) | Action::OneCore(_) | Action::Flush => {
                    false
                }
            };
        }

        async fn keep_drawing(&self) -> bool {
            false
        }

        async fn visit(&self, _: u64, _: Vec<Press>) -> bool {
            true
        }

        /// Each has a window until it is hidden.
        async fn visible(&self, handles: &[u64]) -> Vec<u64> {
            let hidden = &locked(&self.0).hidden;
            let handles = handles.iter().copied();
            handles.filter(|handle| !hidden.contains(handle)).collect()
        }

        fn show_leftovers(&self) {}
    }

    impl FakeRoblox {
        async fn say(&self, user_id: u64, event: LogEvent) {
            let events = locked(&self.0).open[&user_id].events.clone();
            events.send(event).await.unwrap();
            sleep(Duration::from_millis(1)).await;
        }

        async fn end(&self, user_id: u64, how: Result<(), PlayError>) {
            let client = locked(&self.0).open.remove(&user_id).unwrap();
            client.ended.send(how).unwrap();
            sleep(Duration::from_millis(1)).await;
        }
    }

    struct FakeComputer {
        /// Looking whether it starts with Windows panics once.
        panics: AtomicBool,
        lock: watch::Sender<LockState>,
        autostart: AtomicBool,
        transparency: AtomicBool,
        runtime: Mutex<Option<RuntimeState>>,
        works: bool,
    }

    impl Computer for FakeComputer {
        fn lock(&self) -> watch::Receiver<LockState> {
            self.lock.subscribe()
        }

        fn autostart(&self) -> bool {
            assert!(!self.panics.swap(false, Ordering::SeqCst), "as asked");
            self.autostart.load(Ordering::SeqCst)
        }

        fn set_autostart(&self, on: bool) -> bool {
            if self.works {
                self.autostart.store(on, Ordering::SeqCst);
            }
            self.works
        }

        fn windows_transparency(&self) -> bool {
            self.transparency.load(Ordering::SeqCst)
        }

        fn missing(&self) -> Vec<Permission> {
            Vec::new()
        }

        fn runtime(&self) -> Option<RuntimeState> {
            *locked(&self.runtime)
        }

        fn choose(&self, _: Runtime) {}

        fn forget(&self, _: u64) {}
    }

    /// A launcher with the accounts 1 to 3, called User 1 and so on, which has
    /// the lock.
    struct Test {
        launcher: Arc<Launcher<FakeRoblox, FakeComputer>>,
        roblox: FakeRoblox,
        notices: mpsc::UnboundedReceiver<String>,
        folder: TempDir,
    }

    impl Test {
        fn new() -> Test {
            // Nothing listens there.
            Test::with_web("http://127.0.0.1:9")
        }

        /// One whose windows are really hidden.
        fn watching() -> Test {
            let test = Test::new();
            tokio::spawn(test.launcher.watch_windows());
            test
        }

        /// One whose accounts don't wait for each other.
        fn any_server() -> Test {
            let test = Test::new();
            let any = |saved: &mut Saved| saved.settings.same_server = false;
            test.launcher.store.update(any).unwrap();
            test
        }

        fn with_web(url: &str) -> Test {
            let folder = tempdir().unwrap();
            let store = Store::open(folder.path());
            store
                .update(|saved| saved.accounts = (1..=3).map(account).collect())
                .unwrap();
            let computer = FakeComputer {
                panics: AtomicBool::new(false),
                lock: watch::Sender::new(LockState::Held),
                autostart: AtomicBool::new(false),
                transparency: AtomicBool::new(false),
                runtime: Mutex::default(),
                works: true,
            };
            let roblox = FakeRoblox::default();
            let (sender, notices) = mpsc::unbounded_channel();
            Test {
                launcher: Launcher::new(
                    Arc::new(store),
                    Arc::new(Web::with_base(url)),
                    roblox.clone(),
                    computer,
                    Requests::default(),
                    sender,
                ),
                roblox,
                notices,
                folder,
            }
        }

        fn saved(&self) -> Saved {
            self.launcher.store.saved()
        }

        fn session(&self, user_id: u64) -> Option<Secret> {
            self.launcher.store.session(user_id)
        }

        fn log_in(&self, user_id: u64, session: &str) {
            let session = Secret::new(session);
            self.launcher.store.set_session(user_id, &session).unwrap();
        }

        /// The notices since the last call.
        fn told(&mut self) -> Vec<String> {
            std::iter::from_fn(|| self.notices.try_recv().ok()).collect()
        }

        fn starts(&self) -> Vec<(u64, Option<u64>)> {
            locked(&self.roblox.0).starts.clone()
        }

        /// The accounts that start or run.
        fn listed(&self) -> Vec<u64> {
            let running = self.launcher.sessions.running();
            running.iter().map(|running| running.user_id).collect()
        }

        /// Changes the settings the way the window does.
        async fn set(&self, change: impl Fn(&mut Settings)) {
            let mut settings = self.saved().settings;
            change(&mut settings);
            self.launcher.save_settings(settings).await;
        }

        /// Starts the accounts, and gives those whose windows were hidden.
        async fn hidden_after_play(&self, users: &[u64]) -> Vec<u64> {
            self.set(|settings| settings.same_server = false).await;
            assert!(self.launcher.play(users, 1818, None).await);
            sleep((users.len() as u32 + 1) * OPENING).await;
            let running = self.launcher.sessions.running().into_iter();
            let hidden = running.filter(|r| r.hidden && users.contains(&r.user_id));
            let hidden: Vec<u64> = hidden.map(|running| running.user_id).collect();
            let acts = std::mem::take(&mut locked(&self.roblox.0).acts);
            assert_eq!(
                acts,
                hidden
                    .iter()
                    .map(|&id| (id, Action::Hide))
                    .collect::<Vec<_>>()
            );
            hidden
        }

        fn block_writes(&self) {
            // A folder where the temporary file should go makes writes fail.
            fs::create_dir(self.folder.path().join("state.json.tmp")).unwrap();
        }
    }

    fn account(user_id: u64) -> Account {
        Account {
            user_id,
            name: format!("user{user_id}"),
            display_name: format!("User {user_id}"),
            avatar_url: None,
            needs_login: false,
        }
    }

    fn game(place_id: u64, name: &str, icon: Option<&str>) -> Game {
        Game {
            place_id,
            universe_id: 20,
            name: name.into(),
            icon_url: icon.map(|icon| format!("https://tr.rbxcdn.com/{icon}")),
            servers: Vec::new(),
        }
    }

    async fn mount(server: &MockServer, at: &str, answer: ResponseTemplate) {
        Mock::given(path(at))
            .respond_with(answer)
            .mount(server)
            .await;
    }

    fn ok(body: serde_json::Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(body)
    }

    /// Roblox knows this place, and all its pictures are `icon`.
    async fn mount_game(server: &MockServer, place_id: u64, name: &str, icon: Option<&str>) {
        let at = format!("/universes/v1/places/{place_id}/universe");
        mount(server, &at, ok(json!({"universeId": 20}))).await;
        mount(server, "/v1/games", ok(json!({"data": [{"name": name}]}))).await;
        let icon = icon.map(|icon| format!("https://tr.rbxcdn.com/{icon}"));
        let icon = json!({"targetId": place_id, "state": "Completed", "imageUrl": icon});
        mount(server, "/v1/places/gameicons", ok(json!({"data": [icon]}))).await;
    }

    async fn mount_who(server: &MockServer, session: &str, answer: ResponseTemplate) {
        Mock::given(path(WHO))
            .and(header("cookie", format!(".ROBLOSECURITY={session}")))
            .respond_with(answer)
            .mount(server)
            .await;
    }

    fn who(user_id: u64, display_name: &str) -> ResponseTemplate {
        ok(json!({"id": user_id, "name": "new", "displayName": display_name}))
    }

    fn renews(answer: ResponseTemplate, session: &str) -> ResponseTemplate {
        let cookie = format!(".ROBLOSECURITY={session}; domain=.roblox.com; path=/; secure");
        answer.insert_header("set-cookie", cookie)
    }

    async fn until(what: impl Fn() -> bool) {
        let began = tokio::time::Instant::now();
        while !what() {
            assert!(began.elapsed() < Duration::from_secs(10), "it never came");
            sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn where_only_one_can_be_open_a_second_one_isnt_started() {
        const WHY: &str = "Only one at a time.";
        let mut test = Test::any_server();
        let state = |only_one| RuntimeState {
            name: Some("Other"),
            hint: None,
            only_one,
            installed: Default::default(),
        };
        *locked(&test.launcher.computer.runtime) = Some(state(Some(WHY)));
        assert!(!test.launcher.play(&[1, 2], 1818, None).await);
        assert_eq!(test.notices.recv().await.unwrap(), WHY);
        assert_eq!(test.launcher.running(), 0);

        assert!(test.launcher.play(&[1], 1818, None).await);
        assert!(!test.launcher.play(&[2], 1818, None).await);
        assert_eq!(test.launcher.sessions.open_users(), [1]);
        // The same one again is still only one.
        assert!(test.launcher.play(&[1], 1818, None).await);

        *locked(&test.launcher.computer.runtime) = Some(state(None));
        assert!(test.launcher.play(&[2], 1818, None).await);
        assert_eq!(test.launcher.running(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn snapshot_has_no_secrets() {
        let test = Test::new();
        test.log_in(1, COOKIE);
        test.launcher.play(&[1], 1818, None).await;

        let snapshot = test.launcher.snapshot().await.unwrap();

        assert_eq!(snapshot.accounts.len(), 3);
        assert_eq!(snapshot.running.len(), 1);
        let text = format!("{snapshot:?}");
        for secret in [COOKIE, "fake-test-cookie", "roblox-player"] {
            assert!(!text.contains(secret), "{text}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn removing_an_account_also_unselects_it() {
        let mut test = Test::new();
        test.log_in(1, COOKIE);
        let select = |saved: &mut Saved| saved.settings.selected = vec![1, 2];
        test.launcher.store.update(select).unwrap();

        test.launcher.remove_account(1).await;

        assert_eq!(test.saved().accounts, [account(2), account(3)]);
        assert_eq!(test.saved().settings.selected, [2]);
        assert_eq!(test.session(1), None);
        assert!(test.told().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_running_account_is_not_removed() {
        let mut test = Test::new();
        test.log_in(1, COOKIE);
        // It counts from the moment `play` returns, before Roblox is open.
        test.launcher.play(&[1], 1818, None).await;

        test.launcher.remove_account(1).await;

        assert_eq!(test.told(), ["Close User 1 first."]);
        assert_eq!(test.saved().accounts.len(), 3);
        assert_eq!(test.session(1), Some(Secret::new(COOKIE)));
        assert_eq!(test.listed(), [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn play_goes_on_in_the_background() {
        let mut test = Test::new();
        test.set(|settings| settings.same_server = true).await;
        let began = tokio::time::Instant::now();

        assert!(test.launcher.play(&[2, 1, 99, 2], 1818, None).await);

        assert_eq!(began.elapsed(), Duration::ZERO);
        assert_eq!(test.listed(), [2, 1]);
        assert_eq!(test.saved().settings.selected, [2, 1]);
        assert_eq!(test.saved().settings.last_place, Some(1818));

        sleep(2 * OPENING).await;
        assert_eq!(test.starts()[0], (2, Some(1818)));
        sleep(Duration::from_secs(70)).await;
        assert_eq!(test.starts(), [(2, Some(1818)), (1, Some(1818))]);
        // The fake never says a game id.
        assert_eq!(test.told(), ["The accounts may be in different servers."]);
        assert!(test.saved().games.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn hide_all_hides_everyone() {
        let test = Test::watching();
        // It is what a new person has.
        assert_eq!(test.saved().settings.windows, Windows::HideAll);

        assert_eq!(test.hidden_after_play(&[1, 2, 3]).await, [1, 2, 3]);
        let snapshot = test.launcher.snapshot().await.unwrap();
        assert!(snapshot.running.iter().all(|running| running.hidden));
    }

    #[tokio::test(start_paused = true)]
    async fn only_main_shows_only_the_first_place() {
        // The order of the accounts counts, not that of the start.
        let test = Test::watching();
        test.set(|settings| settings.windows = Windows::OnlyMain)
            .await;
        test.launcher.order_accounts(vec![2, 1, 3]).await;
        assert_eq!(test.hidden_after_play(&[3, 1, 2]).await, [3, 1]);

        // The main account isn't part of this start.
        let test = Test::watching();
        test.set(|settings| settings.windows = Windows::OnlyMain)
            .await;
        assert_eq!(test.hidden_after_play(&[2, 3]).await, [2, 3]);
        assert!(test.hidden_after_play(&[1]).await.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn show_all_hides_nobody() {
        let test = Test::watching();
        test.set(|settings| settings.windows = Windows::ShowAll)
            .await;

        assert!(test.hidden_after_play(&[1, 2, 3]).await.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn the_setting_counts_only_for_later_starts() {
        let test = Test::watching();
        assert_eq!(test.hidden_after_play(&[1]).await, [1]);

        test.set(|settings| settings.windows = Windows::ShowAll)
            .await;
        sleep(OPENING).await;
        assert!(test.launcher.sessions.running()[0].hidden);
        assert!(test.hidden_after_play(&[2]).await.is_empty());

        test.set(|settings| settings.windows = Windows::HideAll)
            .await;
        sleep(OPENING).await;
        assert!(!test.launcher.sessions.running()[1].hidden);
        assert_eq!(locked(&test.roblox.0).acts, []);
    }

    #[tokio::test(start_paused = true)]
    async fn the_person_shows_and_hides_windows() {
        let test = Test::watching();
        test.hidden_after_play(&[1, 2]).await;
        let acts = || std::mem::take(&mut locked(&test.roblox.0).acts);

        test.launcher.set_hidden(&[2, 99], false);
        sleep(Duration::from_millis(1)).await;
        assert_eq!(acts(), [(2, Action::Show)]);
        test.launcher.set_hidden(&[2], true);
        sleep(Duration::from_millis(1)).await;
        assert_eq!(acts(), [(2, Action::Hide)]);

        test.launcher.requests.close();
        test.launcher.put_back_hidden().await;
        assert_eq!(acts(), [(1, Action::PutBack), (2, Action::PutBack)]);
        // The window may still ask while the app quits.
        test.launcher.set_hidden(&[1], true);
        sleep(OPENING).await;
        assert_eq!(acts(), []);
    }

    /// Roblox kicks the account for idling. Until a new client could be open.
    async fn idle_kick(test: &Test, user_id: u64) {
        let joining = LogEvent::Joining {
            game_id: GAME_ID.into(),
            place_id: 1818,
        };
        let kick = LogEvent::Disconnected {
            code: Some(278),
            reason: None,
            for_idling: None,
        };
        for event in [joining, LogEvent::Joined, kick] {
            test.roblox.say(user_id, event).await;
        }
        sleep(3 * OPENING).await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_idle_kick_rejoins_only_if_the_person_wants_that() {
        let mut test = Test::any_server();
        test.launcher.play(&[1, 2, 3], 1818, None).await;
        sleep(4 * OPENING).await;
        idle_kick(&test, 1).await;
        assert_eq!(test.starts().len(), 3);

        test.set(|settings| settings.rejoin = true).await;
        idle_kick(&test, 2).await;
        assert_eq!(test.starts()[3..], [(2, Some(1818))]);

        test.set(|settings| settings.rejoin = false).await;
        idle_kick(&test, 3).await;
        assert_eq!(test.starts().len(), 4);
        let snapshot = test.launcher.snapshot().await.unwrap();
        let phases = snapshot.running.iter().map(|running| running.phase);
        let expected = [Phase::Kicked, Phase::Starting, Phase::Kicked];
        assert_eq!(phases.collect::<Vec<_>>(), expected);
        assert!(test.told().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_rejoin_that_fails_is_told_with_the_name() {
        let mut test = Test::any_server();
        // As it was saved the last time.
        let rejoin = |saved: &mut Saved| saved.settings.rejoin = true;
        test.launcher.store.update(rejoin).unwrap();
        let test_again = Launcher::new(
            test.launcher.store.clone(),
            test.launcher.web.clone(),
            test.roblox.clone(),
            FakeComputer {
                panics: AtomicBool::new(false),
                lock: watch::Sender::new(LockState::Held),
                autostart: AtomicBool::new(false),
                transparency: AtomicBool::new(false),
                runtime: Mutex::default(),
                works: true,
            },
            Requests::default(),
            test.launcher.notices.clone(),
        );
        test.launcher = test_again;
        test.launcher.play(&[1], 1818, None).await;
        sleep(2 * OPENING).await;
        locked(&test.roblox.0)
            .errors
            .insert(1, PlayError::TooManyRequests);

        idle_kick(&test, 1).await;
        sleep(Duration::from_secs(60)).await;

        let notice = "User 1 couldn't rejoin. Use Rejoin server in its menu.";
        assert_eq!(test.told(), [notice]);
        assert_eq!(test.starts().len(), 4);
        assert_eq!(test.listed(), [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn hidden_accounts_get_the_saved_ram_limit_and_a_new_one_at_once() {
        let test = Test::watching();
        let limits = || {
            let acts = std::mem::take(&mut locked(&test.roblox.0).acts);
            let limits = acts.into_iter().filter_map(|(_, action)| match action {
                Action::LimitRam(most) => Some(most),
                _ => None,
            });
            limits.collect::<Vec<_>>()
        };
        assert!(test.launcher.play(&[1], 1818, None).await);
        sleep(Duration::from_secs(120)).await;
        // Where there is no limit, a saved one from another system does nothing.
        let given = |limit| Vec::from_iter(ABILITIES.ram_limit.then_some(limit));
        assert_eq!(limits(), given(Some(150 << 20)));

        test.set(|settings| settings.ram_limit = Some(200)).await;
        sleep(Duration::from_secs(1)).await;
        assert_eq!(limits(), given(Some(200 << 20)));
        test.set(|settings| settings.ram_limit = None).await;
        sleep(Duration::from_secs(1)).await;
        assert_eq!(limits(), given(None));
    }

    #[tokio::test(start_paused = true)]
    async fn the_person_rejoins_but_not_while_quitting() {
        let mut test = Test::any_server();
        test.launcher.play(&[1, 2], 1818, None).await;
        sleep(3 * OPENING).await;
        for user_id in [1, 2] {
            test.roblox.say(user_id, LogEvent::Joined).await;
        }

        locked(&test.roblox.0)
            .errors
            .insert(1, PlayError::LoginExpired);
        test.launcher.rejoin(&[1], false);
        sleep(2 * OPENING).await;
        assert_eq!(test.starts().len(), 3);
        assert_eq!(test.told(), ["User 1 has to log in again."]);

        test.launcher.requests.close();
        test.launcher.rejoin(&[2], true);
        sleep(2 * OPENING).await;
        assert_eq!(test.starts().len(), 3);
        assert!(locked(&test.roblox.0).open.contains_key(&2));
    }

    #[tokio::test(start_paused = true)]
    async fn a_waiting_rejoin_closes_nothing_once_the_app_quits() {
        let test = Test::any_server();
        test.launcher.play(&[1, 2], 1818, None).await;
        sleep(3 * OPENING).await;
        for user_id in [1, 2] {
            test.roblox.say(user_id, LogEvent::Joined).await;
        }
        test.launcher.rejoin(&[1, 2], true);
        sleep(OPENING / 2).await;

        // Before anything else of quitting happens.
        assert!(test.launcher.begin_to_quit());
        sleep(3 * OPENING).await;

        assert!(!test.launcher.begin_to_quit());
        assert!(test.launcher.requests.is_closed());
        assert!(locked(&test.roblox.0).open.contains_key(&2));
        assert_eq!(test.starts().len(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_kicked_row_without_roblox_does_not_count_as_running() {
        let test = Test::any_server();
        test.set(|settings| settings.rejoin = true).await;
        test.launcher.play(&[1], 1818, None).await;
        assert_eq!(test.launcher.running(), 1);
        sleep(2 * OPENING).await;
        locked(&test.roblox.0)
            .errors
            .insert(1, PlayError::TooManyRequests);

        idle_kick(&test, 1).await;
        // It will be tried again soon.
        assert_eq!(test.launcher.running(), 1);
        sleep(Duration::from_secs(60)).await;

        assert_eq!(test.listed(), [1]);
        assert_eq!(test.launcher.running(), 0);
    }

    #[tokio::test]
    async fn ordering_accounts_is_saved() {
        let mut test = Test::new();
        let order = |test: &Test| -> Vec<u64> {
            let accounts = Store::open(test.folder.path()).saved().accounts;
            accounts.iter().map(|account| account.user_id).collect()
        };

        test.launcher.order_accounts(vec![3, 1, 2]).await;
        assert_eq!(order(&test), [3, 1, 2]);
        // Unknown ones don't matter, and missing ones stay in their order.
        test.launcher.order_accounts(vec![99, 2, 2]).await;
        assert_eq!(order(&test), [2, 3, 1]);
        let snapshot = test.launcher.snapshot().await.unwrap();
        assert_eq!(snapshot.accounts, [account(2), account(3), account(1)]);
        assert!(test.told().is_empty());

        test.block_writes();
        test.launcher.order_accounts(vec![1]).await;
        assert_eq!(order(&test), [2, 3, 1]);
        assert_eq!(test.told(), ["Couldn't save your changes."]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_play_starts_and_saves_nothing() {
        let mut test = Test::new();
        assert!(!test.launcher.play(&[1], 1818, Some(1)).await);
        assert_eq!(test.told(), ["This private server isn't saved any more."]);
        assert!(test.launcher.play(&[99], 1818, None).await);
        assert!(test.told().is_empty());

        test.launcher.computer.lock.send_replace(LockState::Busy);
        assert!(!test.launcher.play(&[1], 1818, None).await);
        assert_eq!(
            test.told(),
            ["Close Roblox first, then start your accounts here."]
        );

        sleep(2 * OPENING).await;
        assert!(test.starts().is_empty());
        assert!(test.listed().is_empty());
        assert_eq!(test.saved().settings, Settings::default());
    }

    #[tokio::test]
    async fn logs_are_only_for_developers_and_hide_names_from_viewers() {
        let test = Test::new();
        let path = test.folder.path().join("last.log");
        let write = |second: u32, text: &str| {
            format!("2026-12-24T12:00:0{second}.000Z,1.5,6c34,6 {text}\n")
        };
        let log = write(1, "[FLog::Network] serverId: 10.0.0.1|51536")
            + &write(2, "[FLog::Output] User 1 has 5 coins");
        std::fs::write(&path, log).unwrap();
        let read = async || {
            let part = test.launcher.read_log(path.clone(), None, false).await?;
            Some(
                part.lines
                    .into_iter()
                    .map(|line| line.text)
                    .collect::<Vec<_>>(),
            )
        };

        assert_eq!(read().await, None);
        test.set(|settings| settings.developer_mode = true).await;
        assert_eq!(
            read().await.unwrap(),
            ["Joined the game", "User 1 has 5 coins"]
        );
        test.set(|settings| settings.streamer_mode = true).await;
        assert_eq!(read().await.unwrap()[1], "U... has 5 coins");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read().await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_running_account_is_told_at_once() {
        let mut test = Test::any_server();
        test.launcher.play(&[1], 1818, None).await;

        test.launcher.play(&[1, 2], 1818, None).await;
        sleep(Duration::from_millis(1)).await;

        assert_eq!(test.told(), ["User 1 is already running."]);
        assert_eq!(test.listed(), [1, 2]);
        sleep(3 * OPENING).await;
        assert_eq!(test.starts(), [(1, Some(1818)), (2, Some(1818))]);
        assert!(test.told().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn play_works_even_if_nothing_can_be_saved() {
        let mut test = Test::new();
        test.block_writes();

        test.launcher.play(&[1], 1818, None).await;

        assert_eq!(test.told(), ["Couldn't save your changes."]);
        assert_eq!(test.listed(), [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn notices_that_fit_all_accounts_come_once_per_play() {
        for (error, notices) in [
            (PlayError::NotInstalled, vec![NO_ROBLOX]),
            (PlayError::NoConnection, vec!["No internet connection."]),
            (
                PlayError::TooManyRequests,
                vec![
                    "Roblox got too many requests. User 1 didn't start.",
                    "Roblox got too many requests. User 2 didn't start.",
                ],
            ),
            (
                PlayError::Other,
                vec!["Something went wrong at Roblox. Try again later."],
            ),
            (
                PlayError::LoginExpired,
                vec!["User 1 has to log in again.", "User 2 has to log in again."],
            ),
        ] {
            let mut test = Test::any_server();
            locked(&test.roblox.0).errors = HashMap::from([(1, error), (2, error)]);
            for _ in 0..2 {
                test.launcher.play(&[1, 2], 1818, None).await;
                sleep(3 * OPENING).await;
                assert_eq!(test.told(), notices);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_expired_login_is_told_while_the_next_one_starts() {
        let mut test = Test::any_server();
        locked(&test.roblox.0).errors = HashMap::from([(1, PlayError::LoginExpired)]);

        test.launcher.play(&[1, 2], 1818, None).await;
        sleep(OPENING + Duration::from_secs(1)).await;

        assert_eq!(test.told(), ["User 1 has to log in again."]);
        assert_eq!(test.listed(), [2]);
        assert!(locked(&test.roblox.0).open.is_empty());
        sleep(OPENING).await;
        assert_eq!(locked(&test.roblox.0).open.len(), 1);
        assert!(test.told().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_login_is_told_once_per_account_and_play() {
        let mut test = Test::any_server();
        locked(&test.roblox.0).loses_logins = true;
        let texts = [1, 2].map(|id| {
            format!("Couldn't save the new login of User {id}. You may have to log in again.")
        });

        for _ in 0..2 {
            test.launcher.play(&[1, 2], 1818, None).await;
            sleep(3 * OPENING).await;
            assert_eq!(test.told(), texts);
            for user_id in [1, 2] {
                test.roblox.end(user_id, Ok(())).await;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn plays_that_overlap_each_give_their_notices() {
        let mut test = Test::any_server();
        locked(&test.roblox.0).errors =
            HashMap::from([1, 2, 3].map(|id| (id, PlayError::NoConnection)));

        test.launcher.play(&[1, 2], 1818, None).await;
        test.launcher.play(&[3], 1818, None).await;
        sleep(4 * OPENING).await;

        assert_eq!(test.told(), ["No internet connection."; 2]);
    }

    #[tokio::test(start_paused = true)]
    async fn late_notices_belong_to_their_play() {
        let mut test = Test::any_server();
        locked(&test.roblox.0).errors = HashMap::from([(3, PlayError::NoConnection)]);
        test.launcher.play(&[1, 2, 3], 1818, None).await;
        sleep(4 * OPENING).await;
        assert_eq!(test.told(), ["No internet connection."]);

        test.roblox.end(1, Err(PlayError::NoConnection)).await;
        assert!(test.told().is_empty());
        test.roblox.end(2, Err(PlayError::TimedOut)).await;
        assert_eq!(test.told(), ["Roblox didn't open for User 2."]);

        test.launcher.play(&[1], 1818, None).await;
        sleep(2 * OPENING).await;
        test.roblox.end(1, Err(PlayError::NoConnection)).await;
        assert_eq!(test.told(), ["No internet connection."]);
    }

    #[tokio::test(start_paused = true)]
    async fn closing_cancels_a_start() {
        let mut test = Test::new();
        test.launcher.play(&[1], 1818, None).await;

        test.launcher.close_running(1).await;
        sleep(2 * OPENING).await;

        assert!(test.listed().is_empty());
        assert!(test.told().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn only_saved_accounts_get_friends_and_the_notices_have_their_names() {
        // Without a login there is nothing to ask Roblox with.
        let mut test = Test::new();
        assert!(!test.launcher.make_friends(&[1]).await);
        assert!(!test.launcher.make_friends(&[1, 1, 99]).await);
        assert!(test.launcher.make_friends(&[1, 2]).await);
        while test.launcher.friends.progress().running {
            sleep(Duration::from_millis(100)).await;
        }
        sleep(Duration::from_millis(100)).await;

        assert!(
            test.saved()
                .accounts
                .iter()
                .any(|account| account.needs_login)
        );
        let told = test.told();
        assert!(told[0].ends_with(" has to log in again."), "{told:?}");
        assert_eq!(told.last().unwrap(), "1 of 1 friendships didn't work.");

        test.launcher.begin_to_quit();
        assert!(!test.launcher.make_friends(&[1, 2]).await);
    }

    #[tokio::test]
    async fn accounts_get_friends_with_their_own_logins() {
        let server = MockServer::start().await;
        let list = json!({"data": []});
        mount(&server, "/v1/users/1/friends/statuses", ok(list.clone())).await;
        mount(&server, "/v1/users/2/friends/statuses", ok(list)).await;
        for (to, what, session) in [
            (2, "request-friendship", "one"),
            (1, "accept-friend-request", "two"),
        ] {
            Mock::given(path(format!("/v1/users/{to}/{what}")))
                .and(header("cookie", format!(".ROBLOSECURITY={session}")))
                .respond_with(renews(ok(json!({"success": true})), "renewed"))
                .expect(1)
                .mount(&server)
                .await;
        }
        let mut test = Test::with_web(&server.uri());
        test.log_in(1, "one");
        test.log_in(2, "two");
        assert!(test.launcher.make_friends(&[1, 2]).await);
        until(|| !test.launcher.friends.progress().running).await;
        sleep(Duration::from_millis(100)).await;

        assert_eq!(test.told(), ["All 2 accounts are friends."]);
        assert_eq!(test.launcher.friends.progress().accounts[0].friends, 1);
        assert_eq!(test.session(1), Some(Secret::new("renewed")));
        assert_eq!(test.session(2), Some(Secret::new("renewed")));
    }

    #[tokio::test]
    async fn a_game_is_saved_once_and_updated() {
        let server = MockServer::start().await;
        mount_game(&server, 1818, "Old", Some("icon")).await;
        let mut test = Test::with_web(&server.uri());

        assert!(test.launcher.add_game("1818").await);
        assert_eq!(test.saved().games, [game(1818, "Old", Some("icon"))]);

        // A picture that isn't ready keeps the one there is.
        server.reset().await;
        mount_game(&server, 1818, "New", None).await;
        let link = "https://www.roblox.com/games/1818/New";
        assert!(test.launcher.add_game(link).await);
        assert_eq!(test.saved().games, [game(1818, "New", Some("icon"))]);
        assert!(test.told().is_empty());

        test.launcher.remove_game(1818).await;
        assert!(test.saved().games.is_empty());
    }

    const FARM: &str = "https://www.roblox.com/games/1818/x?privateServerLinkCode=0912";
    const SHARED: &str = "https://www.roblox.com/share?code=0a1b&type=Server";
    const LOOK_UP: &str = "/sharelinks/v1/resolve-link";

    fn invite(place_id: u64, link_code: &str) -> ResponseTemplate {
        let invite = json!({"placeId": place_id, "linkCode": link_code});
        ok(json!({"privateServerInviteData": invite}))
    }

    fn servers(test: &Test) -> Vec<(u64, String, u64, String)> {
        let games = test.saved().games;
        let servers = games.into_iter().flat_map(|game| game.servers);
        let all = |one: Server| (one.id, one.name, one.place_id, one.link_code);
        servers.map(all).collect()
    }

    #[tokio::test]
    async fn a_private_server_belongs_to_its_game() {
        let server = MockServer::start().await;
        mount_game(&server, 1818, "Game", None).await;
        // Another place of the same game, and another game.
        mount_game(&server, 1819, "Game", None).await;
        let other = ok(json!({"universeId": 21}));
        mount(&server, "/universes/v1/places/7/universe", other).await;
        let mut test = Test::with_web(&server.uri());
        assert!(test.launcher.add_game("1818").await);

        assert!(test.launcher.add_server(1818, " Farm ", FARM).await);
        let second = "roblox.com/games/1819?privateServerLinkCode=33";
        assert!(test.launcher.add_server(1818, "", second).await);
        let farm = (1, "Farm".to_owned(), 1818, "0912".to_owned());
        let place = (2, "Server 2".to_owned(), 1819, "33".to_owned());
        assert_eq!(servers(&test), [farm.clone(), place.clone()]);
        assert!(test.told().is_empty());

        let other = "roblox.com/games/7?privateServerLinkCode=1";
        for (link, notice) in [
            (other, "This private server belongs to another game."),
            ("1818", "That's not a private server link."),
            ("", "That's not a private server link."),
        ] {
            assert!(!test.launcher.add_server(1818, "x", link).await);
            assert_eq!(test.told(), [notice]);
        }

        // The same one again only gets the name, and the game keeps its servers.
        assert!(test.launcher.add_server(1818, "", FARM).await);
        assert_eq!(servers(&test), [farm, place.clone()]);
        assert!(test.launcher.add_server(1818, "Trading", FARM).await);
        assert!(test.launcher.add_game("1818").await);
        let trading = (1, "Trading".to_owned(), 1818, "0912".to_owned());
        assert_eq!(servers(&test), [trading, place.clone()]);

        let last = |saved: &mut Saved| {
            saved.settings.last_place = Some(1818);
            saved.settings.last_server = Some(1);
        };
        test.launcher.store.update(last).unwrap();
        test.launcher.remove_server(1818, 1).await;
        assert_eq!(servers(&test), [place]);
        assert_eq!(test.saved().settings.last_place, Some(1818));
        assert_eq!(test.saved().settings.last_server, None);
    }

    #[tokio::test]
    async fn a_shared_link_is_looked_up_by_who_is_logged_in() {
        let server = MockServer::start().await;
        mount_game(&server, 1818, "Game", None).await;
        let mut test = Test::with_web(&server.uri());
        assert!(test.launcher.add_game("1818").await);
        assert!(!test.launcher.add_server(1818, "", SHARED).await);
        assert_eq!(
            test.told(),
            ["This link needs an account that is logged in."]
        );

        for user_id in [1, 2] {
            let back = |saved: &mut Saved| {
                saved
                    .accounts
                    .iter_mut()
                    .for_each(|a| a.needs_login = false);
            };
            test.launcher.store.update(back).unwrap();
            test.log_in(user_id, if user_id == 1 { "one" } else { "two" });
        }
        for (session, answer) in [
            ("one", ResponseTemplate::new(401)),
            ("two", renews(invite(1818, "0912"), "renewed")),
        ] {
            Mock::given(path(LOOK_UP))
                .and(header("cookie", format!(".ROBLOSECURITY={session}")))
                .respond_with(answer)
                .mount(&server)
                .await;
        }
        assert!(test.launcher.add_server(1818, "", SHARED).await);
        let found = (1, "Server 1".to_owned(), 1818, "0912".to_owned());
        assert_eq!(servers(&test), [found]);
        assert!(test.told().is_empty());
        assert_eq!(test.session(2), Some(Secret::new("renewed")));
        assert!(test.saved().accounts[0].needs_login);

        server.reset().await;
        let nothing = ok(json!({"privateServerInviteData": null}));
        mount(&server, LOOK_UP, nothing).await;
        assert!(!test.launcher.add_server(1818, "", SHARED).await);
        let notice = "Roblox doesn't accept this private server link.";
        assert_eq!(test.told(), [notice]);
    }

    #[tokio::test(start_paused = true)]
    async fn play_goes_to_the_private_server() {
        let mut test = Test::new();
        let add = |saved: &mut Saved| {
            let mut game = game(1818, "Game", None);
            game.servers.push(Server {
                id: 4,
                name: "Farm".into(),
                place_id: 1819,
                link_code: "0912".into(),
            });
            saved.games = vec![game];
        };
        test.launcher.store.update(add).unwrap();

        assert!(test.launcher.play(&[1], 1818, Some(4)).await);
        sleep(2 * OPENING).await;

        let goal = goal_of(&test.saved(), 1818, Some(4)).unwrap();
        assert_eq!(goal.link_code, Some(Secret::new("0912")));
        assert_eq!(test.starts(), [(1, Some(1819))]);
        assert_eq!(test.saved().settings.last_place, Some(1818));
        assert_eq!(test.saved().settings.last_server, Some(4));
        let text = format!("{:?}", test.launcher.snapshot().await.unwrap());
        assert!(!text.contains("0912"), "{text}");
        // Any server again.
        assert!(test.launcher.play(&[2], 1818, None).await);
        assert_eq!(test.saved().settings.last_server, None);
        assert!(test.told().is_empty());
    }

    #[tokio::test]
    async fn a_game_that_cannot_be_added_is_told() {
        let server = MockServer::start().await;
        let none = json!({"universeId": null});
        mount(&server, "/universes/v1/places/5/universe", ok(none)).await;
        let failed = ResponseTemplate::new(500);
        mount(&server, "/universes/v1/places/6/universe", failed).await;
        mount_game(&server, 7, "Game", None).await;
        let mut test = Test::with_web(&server.uri());
        test.block_writes();

        for (text, notice) in [
            ("", "That's not a place ID or game link."),
            ("1 8", "That's not a place ID or game link."),
            (
                "roblox.com/share?code=1&type=Server",
                "That's a private server link. Use Add server under its game.",
            ),
            ("5", "This game doesn't exist."),
            ("6", "Something went wrong at Roblox. Try again later."),
            ("7", "Couldn't save your changes."),
        ] {
            assert!(!test.launcher.add_game(text).await, "{text}");
            assert_eq!(test.told(), [notice], "{text}");
        }
        let mut offline = Test::new();
        assert!(!offline.launcher.add_game("7").await);
        assert_eq!(offline.told(), ["No internet connection."]);
        assert!(test.saved().games.is_empty());
    }

    fn automation(users: &[u64]) -> Automation {
        Automation {
            id: 1,
            users: users.to_vec(),
            ..Automation::default()
        }
    }

    #[tokio::test]
    async fn settings_are_saved_without_unknown_accounts() {
        let mut test = Test::new();
        let place = |saved: &mut Saved| saved.settings.last_place = Some(1818);
        test.launcher.store.update(place).unwrap();
        // The window didn't know that place yet when it built this.
        let settings = Settings {
            same_server: false,
            selected: vec![3, 99, 1, 3],
            automations: vec![automation(&[99, 1])],
            last_place: None,
            ..Settings::default()
        };

        let answer = test.launcher.save_settings(settings.clone()).await;

        let expected = Settings {
            selected: vec![3, 1],
            automations: vec![automation(&[1])],
            last_place: Some(1818),
            ..settings
        };
        assert_eq!(test.saved().settings, expected);
        assert_eq!(answer.settings, expected);
        let state = test.launcher.snapshot().await.unwrap();
        assert_eq!(answer.revision, state.revision);
        assert!(test.told().is_empty());

        test.block_writes();
        let failed = test.launcher.save_settings(Settings::default()).await;
        assert_eq!(test.saved().settings, expected);
        assert_eq!(failed, answer);
        assert_eq!(test.told(), ["Couldn't save your changes."]);
    }

    #[tokio::test]
    async fn settings_are_saved_in_the_order_they_came() {
        let test = Test::new();
        for _ in 0..5 {
            // They all have to wait for a write.
            let store = test.launcher.store.clone();
            let writing = spawn_blocking(move || {
                let write = |_: &mut Saved| thread::sleep(Duration::from_millis(50));
                store.update(write).unwrap();
            });
            sleep(Duration::from_millis(10)).await;
            let mut saves = tokio::task::JoinSet::new();
            for number in 0..20 {
                let launcher = test.launcher.clone();
                let settings = Settings {
                    selected: vec![number % 3 + 1],
                    players_open: number == 19,
                    ..Settings::default()
                };
                saves.spawn(async move { launcher.save_settings(settings).await });
            }
            saves.join_all().await;
            writing.await.unwrap();

            assert_eq!(test.saved().settings.selected, [2]);
            assert!(test.saved().settings.players_open);
        }
    }

    #[tokio::test]
    async fn autostart_is_what_windows_says() {
        let mut test = Test::new();
        test.launcher.set_autostart(true).await;
        assert!(test.launcher.snapshot().await.unwrap().autostart);
        assert!(test.told().is_empty());

        Arc::get_mut(&mut test.launcher).unwrap().computer.works = false;
        test.launcher.set_autostart(false).await;
        assert!(test.launcher.snapshot().await.unwrap().autostart);
        assert_eq!(test.told(), ["Couldn't save your changes."]);
    }

    #[tokio::test]
    async fn a_login_that_failed_is_told() {
        let mut test = Test::new();
        test.launcher.login_ended(Ok(None)).await;
        assert!(test.told().is_empty());

        test.launcher.login_ended(Err(LoginError::Full)).await;
        assert_eq!(test.told(), ["You can add up to 999 accounts."]);
    }

    /// Every change is told at once if the last one is long ago, and otherwise
    /// a little later, always with the state as it is then.
    #[tokio::test(start_paused = true)]
    async fn states_are_throttled_and_end_with_the_newest() {
        let test = Test::new();
        let sent: Arc<Mutex<Vec<(u128, Snapshot)>>> = Arc::default();
        let began = tokio::time::Instant::now();
        let send = {
            let sent = sent.clone();
            move |state| locked(&sent).push((began.elapsed().as_millis(), state))
        };
        tokio::spawn(test.launcher.send_states(send));
        sleep(Duration::from_secs(1)).await;

        for place_id in 1..=25 {
            let place = move |saved: &mut Saved| saved.settings.last_place = Some(place_id);
            test.launcher.update_quietly(place).await;
            sleep(Duration::from_millis(10)).await;
        }
        sleep(Duration::from_secs(1)).await;
        let places: Vec<_> = locked(&sent)
            .iter()
            .map(|(at, state)| (*at, state.settings.last_place))
            .collect();
        let times: Vec<u128> = places.iter().map(|&(at, _)| at).collect();
        assert_eq!(times, [0, 1000, 1100, 1200, 1300], "{places:?}");
        assert_eq!(places[1].1, Some(1));
        assert_eq!(places[4].1, Some(25));

        // Windows and the sessions are watched too.
        test.launcher.computer.lock.send_replace(LockState::Busy);
        sleep(Duration::from_millis(500)).await;
        assert_eq!(locked(&sent).last().unwrap().1.lock, LockState::Busy);
        test.launcher.computer.lock.send_replace(LockState::Held);
        test.launcher.play(&[1], 1818, None).await;
        sleep(OPENING + SEND_EVERY).await;
        let newest = locked(&sent).last().unwrap().1.clone();
        assert_eq!(newest.lock, LockState::Held);
        assert_eq!(newest.running[0].phase, Phase::Starting);

        test.launcher
            .computer
            .autostart
            .store(true, Ordering::SeqCst);
        test.launcher.check_again();
        sleep(Duration::from_millis(500)).await;
        assert!(locked(&sent).last().unwrap().1.autostart);

        let switch = &test.launcher.computer.transparency;
        for on in [true, false] {
            switch.store(on, Ordering::SeqCst);
            test.launcher.check_again();
            sleep(Duration::from_millis(500)).await;
            assert_eq!(locked(&sent).last().unwrap().1.windows_transparency, on);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_panic_in_one_snapshot_does_not_stop_the_states() {
        let test = Test::new();
        let sent: Arc<Mutex<Vec<Snapshot>>> = Arc::default();
        let send = {
            let sent = sent.clone();
            move |state| locked(&sent).push(state)
        };
        tokio::spawn(test.launcher.send_states(send));
        sleep(Duration::from_secs(1)).await;

        test.launcher.computer.panics.store(true, Ordering::SeqCst);
        test.launcher.check_again();
        sleep(Duration::from_secs(1)).await;
        assert_eq!(locked(&sent).len(), 1);

        test.launcher.remove_account(1).await;
        sleep(Duration::from_secs(1)).await;
        assert_eq!(locked(&sent).len(), 2);
        assert_eq!(locked(&sent)[1].accounts.len(), 2);
    }

    /// Closes the first two connections without an answer, and counts them.
    /// After that the test may answer with the listener.
    fn broken_server() -> (String, Arc<AtomicUsize>, std::net::TcpListener) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let (ours, counted) = (listener.try_clone().unwrap(), count.clone());
        thread::spawn(move || {
            while counted.load(Ordering::SeqCst) < 2 && listener.accept().is_ok() {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        (url, count, ours)
    }

    #[tokio::test]
    async fn a_name_is_looked_up_again_once_there_is_a_connection() {
        let (url, count, listener) = broken_server();
        let test = Test::with_web(&url);
        let name = Arc::new(Mutex::new(None));
        let send = {
            let name = name.clone();
            move |state: Snapshot| {
                let running = state.running.into_iter().next();
                *locked(&name) = running.and_then(|running| running.game_name);
            }
        };
        tokio::spawn(test.launcher.send_states(send));
        test.launcher.play(&[1], 4242, None).await;

        until(|| count.load(Ordering::SeqCst) == 2).await;
        let server = MockServer::builder().listener(listener).start().await;
        mount_game(&server, 4242, "Game", None).await;

        until(|| locked(&name).as_deref() == Some("Game")).await;
    }

    #[tokio::test]
    async fn a_name_is_not_looked_up_after_the_game_has_ended() {
        let (url, count, _listener) = broken_server();
        let test = Test::with_web(&url);
        tokio::spawn(test.launcher.send_states(|_| {}));
        test.launcher.play(&[1], 4242, None).await;
        until(|| count.load(Ordering::SeqCst) == 1).await;

        test.launcher.close_running(1).await;

        until(|| locked(&test.launcher.names).is_empty()).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_game_that_is_not_saved_is_looked_up_once() {
        let server = MockServer::start().await;
        mount_game(&server, 4242, "Other game", None).await;
        let test = Test::with_web(&server.uri());
        let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let send = {
            let seen = seen.clone();
            move |state: Snapshot| {
                let names = state.running.into_iter().map(|running| running.game_name);
                locked(&seen).extend(names);
            }
        };
        tokio::spawn(test.launcher.send_states(send));
        test.launcher.play(&[1], 1818, None).await;
        until(|| !test.starts().is_empty()).await;
        sleep(Duration::from_millis(50)).await;

        // The log says that it went somewhere else.
        let joining = LogEvent::Joining {
            game_id: GAME_ID.into(),
            place_id: 4242,
        };
        test.roblox.say(1, joining).await;
        until(|| locked(&seen).last() == Some(&Some("Other game".into()))).await;
        test.roblox.say(1, LogEvent::Joined).await;
        sleep(Duration::from_millis(500)).await;

        let requests = server.received_requests().await.unwrap();
        let places: Vec<&str> = requests
            .iter()
            .filter(|request| request.url.path().ends_with("/universe"))
            .map(|request| request.url.path())
            .collect();
        // The first one doesn't exist, which isn't asked again either.
        let expected = [1818, 4242].map(|id| format!("/universes/v1/places/{id}/universe"));
        assert_eq!(places, expected);
        assert!(test.saved().games.is_empty());
    }

    #[tokio::test]
    async fn the_refresh_updates_names_and_pictures() {
        let server = MockServer::start().await;
        mount_game(&server, 1818, "New name", Some("icon")).await;
        mount_who(&server, "one", who(1, "New User 1")).await;
        // Another account's answer is never taken.
        mount_who(&server, "two", who(1, "Wrong")).await;
        let picture = json!({
            "targetId": 1, "state": "Completed", "imageUrl": "https://tr.rbxcdn.com/avatar"
        });
        let pictures = ok(json!({"data": [picture]}));
        mount(&server, "/v1/users/avatar-headshot", pictures).await;
        let mut test = Test::with_web(&server.uri());
        test.log_in(1, "one");
        test.log_in(2, "two");
        let old = |saved: &mut Saved| {
            saved.accounts[0].needs_login = true;
            saved.games = vec![game(1818, "Old name", None)];
        };
        test.launcher.store.update(old).unwrap();

        test.launcher.refresh().await;

        let saved = test.saved();
        assert_eq!(saved.games, [game(1818, "New name", Some("icon"))]);
        let expected = Account {
            name: "new".into(),
            display_name: "New User 1".into(),
            avatar_url: Some("https://tr.rbxcdn.com/avatar".into()),
            ..account(1)
        };
        // The third has no session at all.
        let without_login = Account {
            needs_login: true,
            ..account(3)
        };
        assert_eq!(saved.accounts, [expected, account(2), without_login]);
        assert!(test.told().is_empty());
    }

    #[tokio::test]
    async fn the_refresh_keeps_renewed_logins() {
        let server = MockServer::start().await;
        mount_who(&server, "one", renews(who(1, "User 1"), "one-new")).await;
        // Renewed although the request failed.
        let failed = ResponseTemplate::new(500);
        mount_who(&server, "two", renews(failed, "two-new")).await;
        let expired = ResponseTemplate::new(401);
        mount_who(&server, "three", expired).await;
        let test = Test::with_web(&server.uri());
        for (user_id, session) in [(1, "one"), (2, "two"), (3, "three")] {
            test.log_in(user_id, session);
        }

        test.launcher.refresh().await;

        assert_eq!(test.session(1), Some(Secret::new("one-new")));
        assert_eq!(test.session(2), Some(Secret::new("two-new")));
        assert_eq!(test.session(3), Some(Secret::new("three")));
        let expired = test.saved().accounts.into_iter().map(|a| a.needs_login);
        assert_eq!(expired.collect::<Vec<_>>(), [false, false, true]);
    }

    #[tokio::test]
    async fn quitting_waits_for_the_refresh_of_one_login() {
        let server = MockServer::start().await;
        let slow = Duration::from_millis(500);
        let renewed = renews(who(1, "User 1"), "one-new").set_delay(slow);
        mount_who(&server, "one", renewed).await;
        mount_who(&server, "two", renews(who(2, "User 2"), "two-new")).await;
        let test = Test::with_web(&server.uri());
        test.log_in(1, "one");
        test.log_in(2, "two");
        let launcher = test.launcher.clone();
        let refresh = tokio::spawn(async move { launcher.refresh().await });
        while server.received_requests().await.unwrap().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }

        test.launcher.requests.close();
        test.launcher.requests.finished().await;

        assert_eq!(test.session(1), Some(Secret::new("one-new")));
        refresh.await.unwrap();
        // It never began.
        assert_eq!(test.session(2), Some(Secret::new("two")));
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_started_while_quitting() {
        let test = Test::new();
        test.launcher.play(&[1], 1818, None).await;
        assert_eq!(test.launcher.running(), 1);

        test.launcher.requests.close();

        assert!(!test.launcher.play(&[2], 1818, None).await);
        assert_eq!(test.listed(), [1]);
        assert_eq!(test.saved().settings.selected, [1]);
    }

    #[tokio::test]
    async fn a_renewed_login_that_cannot_be_saved_is_told() {
        let server = MockServer::start().await;
        mount_who(&server, "one", renews(who(1, "User 1"), "one-new")).await;
        let mut test = Test::with_web(&server.uri());
        test.log_in(1, "one");
        for user_id in [2, 3] {
            test.log_in(user_id, "other");
        }
        fs::create_dir(test.folder.path().join("sessions.json.tmp")).unwrap();

        test.launcher.refresh().await;

        assert_eq!(
            test.told(),
            ["Couldn't save the new login of User 1. You may have to log in again."]
        );
    }

    #[tokio::test]
    async fn the_refresh_does_not_undo_what_the_person_did() {
        let server = MockServer::start().await;
        let slow = Duration::from_millis(500);
        mount_game(&server, 1818, "Game", None).await;
        let expired = renews(ResponseTemplate::new(401), "renewed").set_delay(slow);
        mount_who(&server, "old", expired).await;
        let test = Test::with_web(&server.uri());
        test.log_in(1, "old");
        test.log_in(2, "old");
        let add = |saved: &mut Saved| saved.games = vec![game(1818, "Game", None)];
        test.launcher.store.update(add).unwrap();

        let refresh = {
            let launcher = test.launcher.clone();
            tokio::spawn(async move { launcher.refresh().await })
        };
        // While the first request is on its way.
        sleep(slow / 5).await;
        assert!(!server.received_requests().await.unwrap().is_empty());
        test.log_in(1, "from the person");
        test.launcher.remove_account(2).await;
        test.launcher.remove_game(1818).await;
        refresh.await.unwrap();

        assert_eq!(test.session(1), Some(Secret::new("from the person")));
        assert_eq!(test.session(2), None);
        let saved = test.saved();
        let users: HashSet<u64> = saved.accounts.iter().map(|a| a.user_id).collect();
        assert_eq!(users, HashSet::from([1, 3]));
        assert!(!saved.accounts[0].needs_login);
        assert!(saved.games.is_empty());
    }
}
