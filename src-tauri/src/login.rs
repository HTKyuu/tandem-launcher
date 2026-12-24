//! Adding an account: the person logs in on Roblox's own page in a separate
//! window with a throwaway browser profile. Only the session cookie is kept.
//!
//! The window has no Tauri permissions: only `main` is in `capabilities/`, and
//! `permissions/default.toml` makes that count for the app's own commands too.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tokio::sync::{Mutex, watch};
use tokio::time::timeout;

use crate::model::{Account, Secret};
use crate::requests::{Requests, UnderWay};
use crate::storage::Store;
use crate::web::{SESSION_COOKIE, Web, WebError};

const LABEL: &str = "login";
const LOGIN_PAGE: &str = "https://www.roblox.com/login";
const MOST_ACCOUNTS: usize = 999;
const CHECK_EVERY: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 1000 });
/// How often a login is checked again when the check itself failed.
const RETRIES: usize = 3;
const RETRY_AFTER: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 3000 });
/// How long WebView2 may take to let go of a profile after its window closed.
const DELETE_FOR: Duration = Duration::from_secs(10);

/// Held while a login window is open.
static ONE_LOGIN: Mutex<()> = Mutex::const_new(());

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginError {
    /// There are too many accounts already.
    Full,
    Web(WebError),
    /// The window or saving the login failed, with the reason.
    Window(String),
}

/// Opens Roblox's login page and saves the account that logs in there. None if
/// the person closes the window, or if one was open already: that one comes to
/// the front. Needs a multi-threaded runtime, like Tauri's.
pub async fn add_account(
    app: &AppHandle,
    store: &Store,
    web: &Web,
    requests: &Requests,
) -> Result<Option<Account>, LoginError> {
    let Ok(_only_one) = ONE_LOGIN.try_lock() else {
        if let Some(window) = app.get_webview_window(LABEL) {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        return Ok(None);
    };

    let app = app.clone();
    let mut login = blocking(move || LoginWindow::open(&app)).await?;
    let result = login.wait(web, requests).await.and_then(|found| {
        found
            .map(|(account, session, _under_way)| {
                // Not `spawn_blocking`: that can't borrow the store.
                tokio::task::block_in_place(|| remember(store, account, &session))
            })
            .transpose()
    });
    login.close().await;
    result
}

/// Deletes the profiles that an earlier run couldn't. Call it at startup, before
/// a login window can open.
pub fn delete_leftovers() {
    // Listed right away, so that a new login's profile can't be among them.
    let leftovers = profiles(&profiles_folder());
    delete_in_background(leftovers);
}

/// The only pages the login window may go to.
pub fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| host == "roblox.com" || host.ends_with(".roblox.com"))
}

/// The open window. Dropping it closes the window and deletes its profile, so
/// that happens however the login ends.
struct LoginWindow {
    window: WebviewWindow,
    /// Turns true, or loses its sender, when the window is gone.
    gone: watch::Receiver<bool>,
    _profile: Profile,
}

impl LoginWindow {
    /// Blocks until the window is there. Not for the main thread.
    fn open(app: &AppHandle) -> Result<LoginWindow, LoginError> {
        let profile = Profile(new_profile(&profiles_folder()).map_err(window_error)?);
        let page = LOGIN_PAGE.parse().expect("the address is valid");
        let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External(page))
            .title("Log in to Roblox")
            .inner_size(480.0, 720.0)
            .min_inner_size(360.0, 480.0)
            .resizable(true)
            .center()
            .prevent_overflow()
            .data_directory(profile.0.clone())
            .on_navigation(allowed)
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_download(|_, _| false)
            .build()
            .map_err(window_error)?;

        let (sender, gone) = watch::channel(false);
        window.on_window_event(move |event| {
            if let WindowEvent::Destroyed = event {
                sender.send_replace(true);
            }
        });
        Ok(LoginWindow {
            window,
            gone,
            _profile: profile,
        })
    }

    async fn wait(&mut self, web: &Web, requests: &Requests) -> Result<Option<Found>, LoginError> {
        let window = &self.window;
        wait_for_login(web, requests, &mut self.gone, || {
            let window = window.clone();
            // On an async thread it would block, on the main thread deadlock.
            blocking(move || session_cookie(&window))
        })
        .await
    }

    /// Closes the window and waits until it is gone, so the next one can open.
    async fn close(self) {
        let mut gone = self.gone.clone();
        drop(self);
        is_gone_within(&mut gone, Duration::from_secs(5)).await;
    }
}

impl Drop for LoginWindow {
    fn drop(&mut self) {
        // Fails if the person closed it, which is just as good.
        let _ = self.window.destroy();
    }
}

/// A browser profile that is deleted when dropped.
struct Profile(PathBuf);

impl Drop for Profile {
    fn drop(&mut self) {
        delete_in_background(vec![self.0.clone()]);
    }
}

/// The account that logged in, with its newest session. The request counts as
/// under way until that is saved.
type Found = (Account, Secret, UnderWay);

/// Checks the window's cookie until it belongs to an account. A check that fails
/// for want of a connection or for too many requests is repeated a few times.
/// None once the window is gone or the app is quitting.
async fn wait_for_login<F: Future<Output = Result<Option<Secret>, LoginError>>>(
    web: &Web,
    requests: &Requests,
    gone: &mut watch::Receiver<bool>,
    read_cookie: impl Fn() -> F,
) -> Result<Option<Found>, LoginError> {
    let mut refused = None;
    let mut retries = 0;
    // A cookie of the window, and what a failed check renewed it to.
    let mut renewed: Option<(Secret, Secret)> = None;
    loop {
        match read_cookie().await {
            Ok(Some(cookie)) if refused.as_ref() != Some(&cookie) => {
                let Some(under_way) = requests.begin() else {
                    return Ok(None);
                };
                let newest = match &renewed {
                    Some((old, new)) if *old == cookie => new.clone(),
                    _ => cookie.clone(),
                };
                // Closing the window cancels the login until Roblox's answer is
                // here. A cookie the lost answer renewed is thrown away with it.
                let reply = tokio::select! {
                    biased;
                    _ = gone.wait_for(|&gone| gone) => return Ok(None),
                    reply = web.who_am_i(&newest) => reply,
                };
                let session = reply.new_session.unwrap_or(newest);
                match reply.value {
                    Ok(account) => return Ok(Some((account, session, under_way))),
                    // Not a finished login, so it takes another cookie.
                    Err(WebError::LoginExpired) => refused = Some(cookie),
                    Err(WebError::NoConnection | WebError::TooManyRequests)
                        if retries < RETRIES =>
                    {
                        retries += 1;
                        renewed = Some((cookie, session));
                        // Quitting doesn't have to wait for the next check.
                        drop(under_way);
                        tokio::select! {
                            biased;
                            () = requests.closed() => return Ok(None),
                            _ = is_gone_within(gone, RETRY_AFTER) => {}
                        }
                    }
                    Err(error) => return Err(LoginError::Web(error)),
                }
            }
            Ok(_) => {}
            // The window may just have closed, and the news is on its way.
            Err(error) => {
                return match is_gone_within(gone, CHECK_EVERY).await {
                    true => Ok(None),
                    false => Err(error),
                };
            }
        }
        if is_gone_within(gone, CHECK_EVERY).await {
            return Ok(None);
        }
    }
}

async fn is_gone_within(gone: &mut watch::Receiver<bool>, time: Duration) -> bool {
    timeout(time, gone.wait_for(|&gone| gone)).await.is_ok()
}

fn session_cookie(window: &WebviewWindow) -> Result<Option<Secret>, LoginError> {
    let page = LOGIN_PAGE.parse().expect("the address is valid");
    let cookies = window.cookies_for_url(page).map_err(window_error)?;
    Ok(cookies
        .iter()
        .find(|cookie| cookie.name() == SESSION_COOKIE && !cookie.value().is_empty())
        .map(|cookie| Secret::new(cookie.value())))
}

/// Saves the account, or updates it if it is there already.
fn remember(store: &Store, mut account: Account, session: &Secret) -> Result<Account, LoginError> {
    let accounts = store.saved().accounts;
    let known = accounts.iter().find(|a| a.user_id == account.user_id);
    if known.is_none() && accounts.len() >= MOST_ACCOUNTS {
        return Err(LoginError::Full);
    }
    account.needs_login = false;
    if let Some(known) = known {
        account.avatar_url = account.avatar_url.or_else(|| known.avatar_url.clone());
    }

    // The session goes first: if a write fails, no account looks logged in
    // without having one.
    store
        .set_session(account.user_id, session)
        .map_err(window_error)?;
    let saved = store.update(|saved| {
        let user_id = account.user_id;
        match saved.accounts.iter_mut().find(|a| a.user_id == user_id) {
            Some(known) => *known = account.clone(),
            None => saved.accounts.push(account.clone()),
        }
    });
    if let Err(error) = saved {
        if known.is_none() {
            // No cookie stays behind for an account that isn't listed.
            let _ = store.forget(account.user_id);
        }
        return Err(window_error(error));
    }
    Ok(account)
}

fn profiles_folder() -> PathBuf {
    env::temp_dir().join("tandem-launcher-login")
}

/// Creates an empty folder with a random name in `base`.
fn new_profile(base: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(base)?;
    Ok(tempfile::Builder::new().tempdir_in(base)?.keep())
}

fn profiles(base: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(base) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn delete_in_background(folders: Vec<PathBuf>) {
    // If there is no thread to be had, the next start deletes them.
    let _ = thread::Builder::new().spawn(move || {
        for folder in folders {
            delete_profile(&folder);
        }
    });
}

/// Deletes the folder, and tries again for a while if files are still in use.
fn delete_profile(folder: &Path) {
    let start = Instant::now();
    while let Err(error) = fs::remove_dir_all(folder) {
        if error.kind() == io::ErrorKind::NotFound || start.elapsed() >= DELETE_FOR {
            return;
        }
        thread::sleep(Duration::from_millis(250));
    }
}

/// Runs what blocks away from the async threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, LoginError> + Send + 'static,
) -> Result<T, LoginError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(window_error)?
}

fn window_error(error: impl ToString) -> LoginError {
    LoginError::Window(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs::OpenOptions;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;
    use tempfile::tempdir;
    use wiremock::matchers::{header, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const WHO: &str = "/v1/users/authenticated";

    fn account(user_id: u64) -> Account {
        Account {
            user_id,
            name: format!("user{user_id}"),
            display_name: format!("User {user_id}"),
            avatar_url: None,
            needs_login: false,
        }
    }

    fn secret(text: &str) -> Secret {
        Secret::new(text)
    }

    /// A store with the accounts 1 to `count`.
    fn store_with(dir: &Path, count: u64) -> Store {
        let store = Store::open(dir);
        store
            .update(|saved| saved.accounts = (1..=count).map(account).collect())
            .unwrap();
        store
    }

    /// Roblox's answer to the cookie `cookie`, expected `times` times.
    async fn answer(server: &MockServer, cookie: &str, times: u64, answer: ResponseTemplate) {
        Mock::given(path(WHO))
            .and(header("cookie", format!(".ROBLOSECURITY={cookie}")))
            .respond_with(answer)
            .expect(times)
            .mount(server)
            .await;
    }

    fn user(user_id: u64) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "id": user_id,
            "name": format!("user{user_id}"),
            "displayName": format!("User {user_id}"),
        }))
    }

    /// `wait_for_login` while nobody quits.
    async fn found_by<F: Future<Output = Result<Option<Secret>, LoginError>>>(
        web: &Web,
        gone: &mut watch::Receiver<bool>,
        read_cookie: impl Fn() -> F,
    ) -> Result<Option<(Account, Secret)>, LoginError> {
        let found = wait_for_login(web, &Requests::default(), gone, read_cookie).await?;
        Ok(found.map(|(account, session, _)| (account, session)))
    }

    #[tokio::test]
    async fn quitting_waits_until_a_finished_login_is_saved() {
        let server = MockServer::start().await;
        let slow = user(1).set_delay(Duration::from_millis(300));
        answer(&server, "cookie", 1, slow).await;
        let web = Web::with_base(&server.uri());
        let requests = Requests::default();
        let (_open, mut gone) = watch::channel(false);
        let cookie = async || Ok(Some(secret("cookie")));

        let quit = async {
            while server.received_requests().await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            requests.close();
        };
        let login = wait_for_login(&web, &requests, &mut gone, cookie);
        let (found, ()) = tokio::join!(login, quit);

        let (found, _, under_way) = found.unwrap().unwrap();
        assert_eq!(found, account(1));
        // Until here it isn't saved yet.
        let finished = requests.finished();
        tokio::pin!(finished);
        let early = timeout(Duration::from_millis(50), &mut finished).await;
        assert!(early.is_err());
        drop(under_way);
        timeout(Duration::from_secs(1), finished).await.unwrap();

        // Another one isn't even looked at.
        let (_open, mut gone) = watch::channel(false);
        let none = wait_for_login(&web, &requests, &mut gone, cookie).await;
        assert!(matches!(none, Ok(None)));
    }

    #[test]
    fn only_roblox_pages_are_allowed() {
        for (url, expected) in [
            ("https://www.roblox.com/login", true),
            ("https://roblox.com/", true),
            ("https://roblox.com:443/", true),
            ("https://auth.roblox.com/a?b=c", true),
            ("http://www.roblox.com", false),
            ("https://www.roblox.com:8443/", false),
            ("https://roblox.com.evil.example", false),
            ("https://evilroblox.com", false),
            ("https://www.roblox.com@evil.example/", false),
            ("https://evil.example/www.roblox.com", false),
            ("http://tauri.localhost/", false),
            ("about:blank", false),
            ("data:text/html,roblox.com", false),
            ("file:///C:/roblox.com", false),
            ("roblox-player:1", false),
        ] {
            assert_eq!(allowed(&Url::parse(url).unwrap()), expected, "{url}");
        }
    }

    #[test]
    fn a_new_account_is_saved_with_its_session() {
        let dir = tempdir().unwrap();
        let store = store_with(dir.path(), 1);

        let added = remember(&store, account(2), &secret("two")).unwrap();

        assert_eq!(added, account(2));
        assert_eq!(store.saved().accounts, [account(1), account(2)]);
        assert_eq!(store.session(2), Some(secret("two")));
    }

    #[test]
    fn adding_the_same_account_updates_it() {
        let dir = tempdir().unwrap();
        let store = store_with(dir.path(), 2);
        let picture = Some("https://tr.rbxcdn.com/1".to_string());
        store
            .update(|saved| {
                saved.accounts[0].needs_login = true;
                saved.accounts[0].avatar_url = picture.clone();
            })
            .unwrap();
        store.set_session(1, &secret("old")).unwrap();
        let renamed = Account {
            name: "renamed".into(),
            ..account(1)
        };

        let updated = remember(&store, renamed.clone(), &secret("new")).unwrap();

        let expected = Account {
            avatar_url: picture,
            ..renamed
        };
        assert_eq!(updated, expected);
        assert_eq!(store.saved().accounts, [expected, account(2)]);
        assert_eq!(store.session(1), Some(secret("new")));
    }

    #[test]
    fn the_1000th_account_is_refused() {
        let dir = tempdir().unwrap();
        let store = store_with(dir.path(), 998);

        remember(&store, account(999), &secret("last")).unwrap();
        let refused = remember(&store, account(1000), &secret("one too many"));
        assert_eq!(refused, Err(LoginError::Full));
        assert_eq!(store.saved().accounts.len(), 999);
        assert_eq!(store.session(1000), None);

        // Logging in again still works.
        remember(&store, account(999), &secret("again")).unwrap();
        assert_eq!(store.saved().accounts.len(), 999);
        assert_eq!(store.session(999), Some(secret("again")));
    }

    #[test]
    fn an_account_is_not_logged_in_if_its_session_cannot_be_saved() {
        let dir = tempdir().unwrap();
        // A folder in the file's place makes every write to it fail.
        std::fs::create_dir(dir.path().join("sessions.json")).unwrap();
        let store = store_with(dir.path(), 1);
        store
            .update(|saved| saved.accounts[0].needs_login = true)
            .unwrap();
        let before = store.saved();

        for user_id in [1, 2] {
            let failed = remember(&store, account(user_id), &secret("cookie-text"));
            let Err(LoginError::Window(reason)) = failed else {
                panic!("{failed:?}");
            };
            assert!(!reason.contains("cookie-text"), "{reason}");
        }
        assert_eq!(store.saved(), before);
    }

    #[test]
    fn no_session_stays_behind_if_a_new_account_cannot_be_saved() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join("state.json")).unwrap();
        let store = Store::open(dir.path());

        let failed = remember(&store, account(1), &secret("one"));

        assert!(matches!(failed, Err(LoginError::Window(_))), "{failed:?}");
        assert_eq!(store.session(1), None);
    }

    #[tokio::test]
    async fn the_newest_session_is_kept() {
        let server = MockServer::start().await;
        let renewed = user(1).insert_header(
            "set-cookie",
            ".ROBLOSECURITY=newer; domain=.roblox.com; path=/; secure; HttpOnly",
        );
        answer(&server, "first", 1, renewed).await;
        answer(&server, "plain", 1, user(2)).await;
        let web = Web::with_base(&server.uri());

        for (cookie, user_id, kept) in [("first", 1, "newer"), ("plain", 2, "plain")] {
            let (_open, mut gone) = watch::channel(false);
            let found = found_by(&web, &mut gone, async || Ok(Some(secret(cookie)))).await;
            assert_eq!(found, Ok(Some((account(user_id), secret(kept)))));
        }
    }

    #[tokio::test]
    async fn a_refused_cookie_is_asked_about_only_once() {
        let server = MockServer::start().await;
        answer(&server, "guest", 1, ResponseTemplate::new(401)).await;
        answer(&server, "done", 1, user(1)).await;
        let web = Web::with_base(&server.uri());
        let (_open, mut gone) = watch::channel(false);
        let reads = AtomicUsize::new(0);

        let found = found_by(&web, &mut gone, async || {
            Ok(match reads.fetch_add(1, Ordering::Relaxed) {
                0 => None,
                1..5 => Some(secret("guest")),
                _ => Some(secret("done")),
            })
        })
        .await;

        assert_eq!(found, Ok(Some((account(1), secret("done")))));
        // The server checks the number of requests when it is dropped.
    }

    /// A server that hangs up on the first `failures` requests, and what counts
    /// the requests.
    fn unstable(failures: usize) -> (Web, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let web = Web::with_base(&format!("http://{}", listener.local_addr().unwrap()));
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 4096]);
                if count.fetch_add(1, Ordering::SeqCst) < failures {
                    continue;
                }
                let body = json!({ "id": 1, "name": "user1", "displayName": "User 1" }).to_string();
                let length = body.len();
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {length}\r\n\r\n{body}"
                );
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        (web, requests)
    }

    #[tokio::test]
    async fn a_login_survives_three_checks_without_a_connection() {
        let gone_offline = Err(LoginError::Web(WebError::NoConnection));
        let found = Ok(Some((account(1), secret("cookie"))));
        for (failures, asked, expected) in [(1, 2, &found), (3, 4, &found), (4, 4, &gone_offline)] {
            let (web, requests) = unstable(failures);
            let (_open, mut gone) = watch::channel(false);

            let start = Instant::now();
            let result = found_by(&web, &mut gone, async || Ok(Some(secret("cookie")))).await;

            assert_eq!(&result, expected);
            assert_eq!(requests.load(Ordering::SeqCst), asked);
            assert!(start.elapsed() >= RETRY_AFTER * (asked as u32 - 1));
        }
    }

    #[tokio::test]
    async fn a_cookie_renewed_by_a_failed_check_is_kept() {
        let server = MockServer::start().await;
        let too_many = || ResponseTemplate::new(429).insert_header("retry-after", "0");
        let renewed = too_many().insert_header(
            "set-cookie",
            ".ROBLOSECURITY=newer; domain=.roblox.com; path=/; secure; HttpOnly",
        );
        answer(&server, "first", 1, renewed).await;
        // `Web` itself repeats the request three times.
        Mock::given(path(WHO))
            .and(header("cookie", ".ROBLOSECURITY=newer"))
            .respond_with(too_many())
            .up_to_n_times(3)
            .expect(3)
            .mount(&server)
            .await;
        answer(&server, "newer", 1, user(1)).await;
        let web = Web::with_base(&server.uri());
        let (_open, mut gone) = watch::channel(false);

        // The window doesn't know the new one.
        let found = found_by(&web, &mut gone, async || Ok(Some(secret("first")))).await;

        assert_eq!(found, Ok(Some((account(1), secret("newer")))));
    }

    #[tokio::test]
    async fn closing_or_quitting_between_two_checks_cancels_at_once() {
        for quits in [false, true] {
            let (web, asked) = unstable(9);
            let requests = Requests::default();
            let (open, mut gone) = watch::channel(false);
            let cookie = async || Ok(Some(secret("cookie")));
            let cancel = async {
                while asked.load(Ordering::SeqCst) == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                // Until the check has failed.
                tokio::time::sleep(RETRY_AFTER / 4).await;
                if quits {
                    requests.close();
                    // Nothing is under way that quitting would have to wait for.
                    let finished = timeout(RETRY_AFTER / 4, requests.finished());
                    finished.await.unwrap();
                } else {
                    open.send_replace(true);
                }
                Instant::now()
            };

            let login = async {
                let found = wait_for_login(&web, &requests, &mut gone, cookie).await;
                (found, Instant::now())
            };
            let ((found, ended), cancelled) = tokio::join!(login, cancel);

            assert!(matches!(found, Ok(None)));
            assert!(ended.saturating_duration_since(cancelled) < RETRY_AFTER / 4);
            assert_eq!(asked.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn other_errors_end_the_login() {
        let server = MockServer::start().await;
        answer(&server, "cookie", 1, ResponseTemplate::new(500)).await;
        let web = Web::with_base(&server.uri());
        let (_open, mut gone) = watch::channel(false);

        let found = found_by(&web, &mut gone, async || Ok(Some(secret("cookie")))).await;

        assert_eq!(found, Err(LoginError::Web(WebError::Unexpected(500))));
    }

    #[tokio::test]
    async fn closing_the_window_ends_the_wait() {
        let web = Web::with_base("http://127.0.0.1:1");
        let reads = AtomicUsize::new(0);
        let (open, mut gone) = watch::channel(false);

        let found = found_by(&web, &mut gone, async || {
            if reads.fetch_add(1, Ordering::Relaxed) == 2 {
                open.send_replace(true);
            }
            Ok(None)
        })
        .await;

        assert_eq!(found, Ok(None));
        assert_eq!(reads.into_inner(), 3);
    }

    #[tokio::test]
    async fn closing_the_window_cancels_the_check() {
        let slow = Duration::from_secs(1);
        for reply in [
            user(1).set_delay(slow),
            ResponseTemplate::new(500).set_delay(slow),
            // Here the window closes while the repeat is being waited for.
            ResponseTemplate::new(429).insert_header("retry-after", "1"),
        ] {
            let server = MockServer::start().await;
            answer(&server, "cookie", 1, reply).await;
            let web = Web::with_base(&server.uri());
            let (open, mut gone) = watch::channel(false);
            let close = async {
                while server.received_requests().await.unwrap().is_empty() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                open.send_replace(true);
                Instant::now()
            };

            let (found, closed) = tokio::join!(
                async {
                    let found =
                        found_by(&web, &mut gone, async || Ok(Some(secret("cookie")))).await;
                    (found, Instant::now())
                },
                close
            );

            assert_eq!(found.0, Ok(None));
            assert!(found.1.duration_since(closed) < slow / 2);
            // Long enough for a repeat to arrive, if there was one. The server
            // checks the number of requests when it is dropped.
            tokio::time::sleep(slow + Duration::from_millis(200)).await;
        }
    }

    #[tokio::test]
    async fn a_window_that_closes_while_its_cookies_are_read_is_no_error() {
        let web = Web::with_base("http://127.0.0.1:1");
        let failed = LoginError::Window("no window".into());

        let (open, mut gone) = watch::channel(false);
        let found = found_by(&web, &mut gone, async || {
            open.send_replace(true);
            Err(failed.clone())
        })
        .await;
        assert_eq!(found, Ok(None));

        let (_open, mut gone) = watch::channel(false);
        let found = found_by(&web, &mut gone, async || Err(failed.clone())).await;
        assert_eq!(found, Err(failed));
    }

    #[test]
    fn every_profile_is_a_new_folder() {
        let dir = tempdir().unwrap();
        let base = dir.path().join("not there yet");
        assert!(profiles(&base).is_empty());

        let first = new_profile(&base).unwrap();
        let second = new_profile(&base).unwrap();

        assert_ne!(first, second);
        let mut found = profiles(&base);
        found.sort();
        let mut expected = vec![first, second];
        expected.sort();
        assert_eq!(found, expected);
    }

    #[test]
    fn a_profile_is_deleted_once_its_files_are_free() {
        let dir = tempdir().unwrap();
        let folder = new_profile(dir.path()).unwrap();
        let held = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(folder.join("held"))
            .unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            drop(held);
        });

        let start = Instant::now();
        delete_profile(&folder);

        assert!(start.elapsed() >= Duration::from_millis(600));
        assert!(!folder.exists());
        assert!(dir.path().exists());
        release.join().unwrap();
    }
}
