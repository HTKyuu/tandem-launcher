//! What the window can ask for, and the state and notices it gets. The window
//! only knows `Backend`, so src/demo.rs can take the place of Roblox.

mod dressing;
mod friending;
mod launcher;
pub(crate) mod notices;
mod servers;
pub mod snapshot;
pub mod usage;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::{Builder, Runtime};
use tokio::sync::{mpsc, oneshot, watch};

use crate::avatars::{Dressing, Item};
use crate::friends::Friending;
use crate::log_view::{LogPart, Progress};
use crate::login;
use crate::model::preset::ItemId;
use crate::model::{self, Closing, Settings};
use crate::platform::LockState;
use crate::platform::Picture;
use crate::platform::camera::Camera;
use crate::platform::lock::Lock;
use crate::platform::quiet::Client;
use crate::platform::shell::{autostart, glass};
use crate::platform::visit;
use crate::platform::{
    Meter, PUTS_BACK_AT_END, Permission, RuntimeState, meter, permissions, runtimes,
};
use crate::requests::Requests;
use crate::sessions::roblox::RobloxStarter;
use crate::storage::Store;
use crate::web::Web;
use launcher::{Computer, Launcher};
use snapshot::{SavedSettings, Snapshot};
use usage::{Details, Load};

/// What the window hears without asking.
#[derive(Clone, Debug)]
pub enum Event {
    /// Now and after every change.
    State(Box<Snapshot>),
    /// Something to read for the person.
    Notice(String),
    /// The person wants to see the window: a click in the tray or a second start.
    Open,
    /// The person chose Quit in the tray.
    Quit,
    /// All is done, so the app can end.
    End,
}

/// An error means that there is none, because the app is ending.
pub type Answer<T> = oneshot::Receiver<T>;

/// What the window asks for. Nothing here blocks. What doesn't work comes as a
/// notice.
pub trait Backend: Send + Sync + 'static {
    /// Opens the window to log in. Answers once it is closed.
    fn add_account(&self) -> Answer<()>;
    /// Refused with a notice while the account is running.
    fn remove_account(&self, user_id: u64);
    /// Accounts that aren't in there stay in their order at the end. Answers with
    /// all as they are saved afterwards.
    fn order_accounts(&self, user_ids: Vec<u64>) -> Answer<Option<Snapshot>>;
    /// Takes a place id or a link. False if the game wasn't saved.
    fn add_game(&self, text: String) -> Answer<bool>;
    fn remove_game(&self, place_id: u64);
    /// Takes a link to a private server of this saved game. False if it wasn't
    /// saved.
    fn add_server(&self, place_id: u64, name: String, link: String) -> Answer<bool>;
    fn remove_server(&self, place_id: u64, server_id: u64);
    /// Saves all but `last_place` and `last_server`. Answers with what is saved afterwards.
    fn save_settings(&self, settings: Settings) -> Answer<SavedSettings>;
    fn set_autostart(&self, on: bool) -> Answer<()>;
    /// Starts the accounts. Answers once they are listed as running. False if
    /// nothing was started. Without a private server Roblox chooses one.
    fn play(&self, user_ids: Vec<u64>, place_id: u64, server_id: Option<u64>) -> Answer<bool>;
    /// Can take a few seconds.
    fn close_running(&self, user_id: u64) -> Answer<()>;
    /// Closes running accounts and starts them again one after another.
    fn rejoin(&self, user_ids: Vec<u64>, same_server: bool);
    fn set_hidden(&self, user_ids: Vec<u64>, hidden: bool);
    /// False if it is still busy with others.
    fn make_friends(&self, user_ids: Vec<u64>) -> Answer<bool>;
    fn stop_friends(&self);
    fn friending(&self) -> Friending;
    /// What Roblox itself gives away for avatars. None if that couldn't be asked.
    fn free_items(&self) -> Answer<Option<Arc<[Item]>>>;
    /// Gets the accounts the items and puts them on. `is_all` takes everything else
    /// off. Answers once it has begun. False if it hasn't.
    fn wear(&self, user_ids: Vec<u64>, items: Vec<ItemId>, is_all: bool) -> Answer<bool>;
    fn stop_wearing(&self);
    fn dressing(&self) -> Dressing;
    /// What the running accounts use. Measures only when asked, so ask only while
    /// somebody sees it. The first answer can take half a second.
    fn load(&self) -> Answer<Option<Load>>;
    /// None if the account's Roblox isn't open.
    fn details(&self, user_id: u64) -> Answer<Option<Details>>;
    /// What is new in the account's log since `from`, or all of it.
    fn logs(
        &self,
        user_id: u64,
        from: Option<Progress>,
        everything: bool,
    ) -> Answer<Option<LogPart>>;
    /// What is in the window of the first of these accounts that has a shown one, and
    /// whose it is. The window gets the size for clicks until `end_preview`.
    fn preview(&self, user_ids: Vec<u64>) -> Answer<Option<(u64, Picture)>>;
    /// The window gets its own size back.
    fn end_preview(&self);
    /// The file of a picture at Roblox.
    fn picture(&self, url: String) -> Answer<Option<Vec<u8>>>;
    /// Something in Windows may have changed. The state comes again.
    fn check_again(&self);
    /// The system asks the person to allow it, or shows where they can.
    fn ask_for(&self, permission: Permission);
    /// Whether closing the window only hides it.
    fn closes_to_tray(&self) -> bool;
    /// How many accounts are running.
    fn running(&self) -> usize;
    /// Ends all in order. `Event::End` comes when that is done. False if it
    /// quits already.
    fn quit(&self) -> bool;
    /// The app ends now, maybe because Windows shuts down.
    fn end(&self);
}

/// How long the system has to wait for the app if it ends it at once.
const ENDS_WITHIN: Duration = Duration::from_secs(5);

/// The real one.
pub struct App {
    runtime: Runtime,
    launcher: Arc<Launcher<RobloxStarter, ThisComputer>>,
    /// The one the launcher uses. Knows the process ids.
    starter: RobloxStarter,
    meter: Arc<Meter>,
    camera: Arc<Camera>,
    /// Quitting waits for them.
    requests: Requests,
    events: mpsc::UnboundedSender<Event>,
}

struct ThisComputer {
    lock: Lock,
}

impl Computer for ThisComputer {
    fn lock(&self) -> watch::Receiver<LockState> {
        self.lock.changes()
    }

    fn autostart(&self) -> bool {
        autostart::is_on()
    }

    fn set_autostart(&self, on: bool) -> bool {
        autostart::set(on)
    }

    fn windows_transparency(&self) -> bool {
        glass::windows_transparency()
    }

    fn missing(&self) -> Vec<Permission> {
        let all = [Permission::Input, Permission::Pictures, Permission::Flags].into_iter();
        all.filter(|&one| !permissions::has(one)).collect()
    }

    fn runtime(&self) -> Option<RuntimeState> {
        runtimes::state()
    }

    fn choose(&self, runtime: model::Runtime) {
        runtimes::choose(runtime);
    }

    fn forget(&self, user_id: u64) {
        runtimes::forget(user_id);
    }
}

impl App {
    /// Loads what is saved in `folder` and starts what runs in the background.
    pub fn start(folder: &Path, lock: Lock, events: mpsc::UnboundedSender<Event>) -> Arc<App> {
        // It mostly waits, so two threads are plenty.
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("Windows has threads left");
        let _here = runtime.enter();
        let store = Arc::new(Store::open(folder));
        let requests = Requests::default();
        let web = Arc::new(Web::new(requests.clone()));
        let starter = RobloxStarter::new(
            store.clone(),
            web.clone(),
            requests.clone(),
            folder.join("roblox-files-changed"),
        );
        let (sender, mut notices) = mpsc::unbounded_channel();
        let launcher = Launcher::new(
            store,
            web,
            starter.clone(),
            ThisComputer { lock },
            requests.clone(),
            sender,
        );

        // Sending fails only if the window is gone.
        let states = events.clone();
        runtime.spawn(launcher.send_states(move |state| {
            let _ = states.send(Event::State(Box::new(state)));
        }));
        let texts = events.clone();
        runtime.spawn(async move {
            while let Some(text) = notices.recv().await {
                let _ = texts.send(Event::Notice(text));
            }
        });
        runtime.spawn(launcher.watch_windows());
        runtime.spawn(launcher.watch_automations());
        let refreshed = launcher.clone();
        runtime.spawn(async move { refreshed.refresh().await });

        let meter = Arc::new(meter::start());
        drop(_here);
        Arc::new(App {
            runtime,
            launcher,
            starter,
            meter,
            camera: Arc::default(),
            requests,
            events,
        })
    }

    /// The settings as they are saved, for the first picture of the window.
    pub fn settings(&self) -> Settings {
        self.launcher.store.saved().settings
    }

    /// The running accounts whose Roblox is open, with its process id.
    fn clients(&self) -> Vec<(u64, u32)> {
        let users = self.launcher.running_users().into_iter();
        users
            .filter_map(|user_id| Some((user_id, self.starter.pid(user_id)?)))
            .collect()
    }

    fn answer<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Answer<T> {
        let (sender, answer) = oneshot::channel();
        self.runtime.spawn(async move {
            // Fails if nobody waits for it any more.
            let _ = sender.send(work.await);
        });
        answer
    }

    fn answer_blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Answer<T> {
        let (sender, answer) = oneshot::channel();
        self.runtime.spawn_blocking(move || {
            let _ = sender.send(work());
        });
        answer
    }
}

impl Backend for App {
    fn add_account(&self) -> Answer<()> {
        let launcher = self.launcher.clone();
        self.answer(async move {
            let Launcher {
                store,
                web,
                requests,
                ..
            } = &*launcher;
            let result = login::add_account(store, web, requests).await;
            launcher.login_ended(result).await;
        })
    }

    fn remove_account(&self, user_id: u64) {
        let launcher = self.launcher.clone();
        self.runtime
            .spawn(async move { launcher.remove_account(user_id).await });
    }

    fn order_accounts(&self, user_ids: Vec<u64>) -> Answer<Option<Snapshot>> {
        let launcher = self.launcher.clone();
        self.answer(async move {
            launcher.order_accounts(user_ids).await;
            launcher.snapshot().await
        })
    }

    fn add_game(&self, text: String) -> Answer<bool> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.add_game(&text).await })
    }

    fn remove_game(&self, place_id: u64) {
        let launcher = self.launcher.clone();
        self.runtime
            .spawn(async move { launcher.remove_game(place_id).await });
    }

    fn add_server(&self, place_id: u64, name: String, link: String) -> Answer<bool> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.add_server(place_id, &name, &link).await })
    }

    fn remove_server(&self, place_id: u64, server_id: u64) {
        let launcher = self.launcher.clone();
        self.runtime
            .spawn(async move { launcher.remove_server(place_id, server_id).await });
    }

    fn save_settings(&self, settings: Settings) -> Answer<SavedSettings> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.save_settings(settings).await })
    }

    fn set_autostart(&self, on: bool) -> Answer<()> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.set_autostart(on).await })
    }

    fn play(&self, user_ids: Vec<u64>, place_id: u64, server_id: Option<u64>) -> Answer<bool> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.play(&user_ids, place_id, server_id).await })
    }

    fn close_running(&self, user_id: u64) -> Answer<()> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.close_running(user_id).await })
    }

    fn rejoin(&self, user_ids: Vec<u64>, same_server: bool) {
        let _here = self.runtime.enter();
        self.launcher.rejoin(&user_ids, same_server);
    }

    fn set_hidden(&self, user_ids: Vec<u64>, hidden: bool) {
        let _here = self.runtime.enter();
        self.launcher.set_hidden(&user_ids, hidden);
    }

    fn make_friends(&self, user_ids: Vec<u64>) -> Answer<bool> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.make_friends(&user_ids).await })
    }

    fn stop_friends(&self) {
        self.launcher.friends.stop();
    }

    fn friending(&self) -> Friending {
        self.launcher.friends.progress()
    }

    fn free_items(&self) -> Answer<Option<Arc<[Item]>>> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.free_items().await.ok() })
    }

    fn wear(&self, user_ids: Vec<u64>, items: Vec<ItemId>, is_all: bool) -> Answer<bool> {
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.wear(&user_ids, &items, is_all).await })
    }

    fn stop_wearing(&self) {
        self.launcher.avatars.stop();
    }

    fn dressing(&self) -> Dressing {
        self.launcher.avatars.progress()
    }

    fn load(&self) -> Answer<Option<Load>> {
        let clients = self.clients();
        let meter = self.meter.clone();
        self.answer(async move {
            let pids = clients.iter().map(|&(_, pid)| pid).collect();
            Some(Load::new(&clients, &meter.read(pids).await?))
        })
    }

    fn details(&self, user_id: u64) -> Answer<Option<Details>> {
        let pid = self.starter.pid(user_id);
        self.answer_blocking(move || {
            let pid = pid?;
            let window = Client::open(pid)?.window_size();
            Some(Details { pid, window })
        })
    }

    fn logs(
        &self,
        user_id: u64,
        from: Option<Progress>,
        everything: bool,
    ) -> Answer<Option<LogPart>> {
        let path = self.starter.log(user_id);
        let launcher = self.launcher.clone();
        self.answer(async move { launcher.read_log(path?, from, everything).await })
    }

    fn preview(&self, user_ids: Vec<u64>) -> Answer<Option<(u64, Picture)>> {
        let clients = self.clients();
        let camera = self.camera.clone();
        let round = camera.round();
        self.answer_blocking(move || {
            let client = |id: &u64| {
                let &(id, pid) = clients.iter().find(|client| client.0 == *id)?;
                Some((id, Client::open(pid)?))
            };
            let clients: Vec<_> = user_ids.iter().filter_map(client).collect();
            camera.picture(round, &clients)
        })
    }

    fn end_preview(&self) {
        let camera = self.camera.clone();
        self.runtime.spawn_blocking(move || camera.end());
    }

    fn picture(&self, url: String) -> Answer<Option<Vec<u8>>> {
        let web = self.launcher.web.clone();
        self.answer(async move { web.picture(&url).await })
    }

    fn check_again(&self) {
        self.launcher.check_again();
    }

    fn ask_for(&self, permission: Permission) {
        self.runtime
            .spawn_blocking(move || permissions::ask(permission));
    }

    fn closes_to_tray(&self) -> bool {
        self.launcher.store.saved().settings.closing == Closing::Tray
    }

    fn running(&self) -> usize {
        self.launcher.running()
    }

    /// No renewed login gets lost, and every Roblox that the launcher opened is
    /// closed. If one stays, its window comes back to the taskbar: nobody else could
    /// do that.
    fn quit(&self) -> bool {
        if !self.launcher.begin_to_quit() {
            return false;
        }
        login::hide();
        let (launcher, requests) = (self.launcher.clone(), self.requests.clone());
        let events = self.events.clone();
        self.runtime.spawn(async move {
            // A Roblox that is just being opened counts as a request.
            tokio::join!(requests.finished(), launcher.close_all());
            launcher.put_back_hidden().await;
            // A key that is just pressed for an automation is let go first.
            let visited = tokio::task::spawn_blocking(|| drop(visit::hands()));
            let _ = tokio::time::timeout(Duration::from_secs(5), visited).await;
            let _ = events.send(Event::End);
        });
        true
    }

    fn end(&self) {
        if PUTS_BACK_AT_END {
            self.finish_now();
        }
        self.starter.end();
    }
}

impl App {
    /// The part of `quit` that can't wait for the next start: a renewed login is saved,
    /// a key that is just pressed is let go, and a window gets its size back. Blocks
    /// until that is done, but never for long. After `quit` there is nothing left.
    fn finish_now(&self) {
        self.launcher.begin_to_quit();
        let (requests, camera) = (self.requests.clone(), self.camera.clone());
        let (sender, done) = std::sync::mpsc::channel();
        self.runtime.spawn(async move {
            let put_back = tokio::task::spawn_blocking(move || {
                drop(visit::hands());
                camera.end();
            });
            let _ = tokio::join!(requests.finished(), put_back);
            let _ = sender.send(());
        });
        let _ = done.recv_timeout(ENDS_WITHIN);
    }
}
