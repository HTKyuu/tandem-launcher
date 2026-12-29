//! The window with Roblox's login page, in WebKitGTK. Its browser keeps everything only
//! in memory, and all of it is gone with the window.
//!
//! GTK wants a main thread of its own, and the app has none to give. So the app starts
//! itself once more, only for this window, and both talk through pipes that nobody else
//! can read. WebKitGTK is loaded only there: without it everything else still works.

mod page;

use std::env;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{self, Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use tokio::sync::watch;

use crate::login::LOGIN_PAGE;
use crate::model::Secret;

/// What the app calls itself with to be only this window.
const ALONE: &str = "--login-window";
/// After `ALONE`: only tells whether the window could be shown.
const CHECK: &str = "--check";
/// How long the window may take to come up. The first time WebKit is slow.
const OPENS_WITHIN: Duration = Duration::from_secs(30);

// What both say, one in every line.
const READY: &str = "ready";
const COOKIE: &str = "cookie ";
const SHOW: &str = "show";
const HIDE: &str = "hide";

/// What went wrong, in words.
type Failure = String;
/// None as long as nobody logged in.
type Cookie = Result<Option<Secret>, Failure>;

/// Closes when it is dropped.
pub struct Window {
    child: Child,
    session: Arc<Mutex<Option<Secret>>>,
}

/// How to reach the open window. There is at most one.
static OPEN: Mutex<Option<ChildStdin>> = Mutex::new(None);

impl Window {
    /// Opens the window. Blocks until it is there. `gone` turns true when it is
    /// closed. The browser needs no folder for its profile.
    pub fn open(_: &Path, gone: watch::Sender<bool>) -> Result<Window, Failure> {
        let program = env::current_exe().map_err(|error| error.to_string())?;
        let mut child = Command::new(program)
            .arg(ALONE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        *open() = child.stdin.take();
        let said = child.stdout.take().ok_or("it can't be heard")?;
        let session = Arc::new(Mutex::new(None));
        let (ready, is_ready) = mpsc::channel();
        let found = session.clone();
        let window = Window { child, session };
        let listen = move || {
            for line in BufReader::new(said).lines().map_while(Result::ok) {
                if line == READY {
                    let _ = ready.send(());
                } else if let Some(cookie) = line.strip_prefix(COOKIE) {
                    *lock(&found) = Some(Secret::new(cookie));
                }
            }
            // Its end of the pipe goes with it. So does `ready`.
            gone.send_replace(true);
        };
        thread::Builder::new()
            .name("login".into())
            .spawn(listen)
            .map_err(|error| error.to_string())?;
        // Dropping the window ends it, if it hasn't by itself.
        match is_ready.recv_timeout(OPENS_WITHIN) {
            Ok(()) => Ok(window),
            Err(_) => Err("the window didn't open".into()),
        }
    }

    /// The session cookie, once Roblox has set it.
    pub async fn cookie(&self) -> Cookie {
        Ok(lock(&self.session).clone())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // It only shows a page, so there is nothing to save.
        *open() = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Whether this process is only there for the login window. Then that is over now.
pub fn ran_alone() -> bool {
    let is_alone = env::args_os().nth(1).is_some_and(|first| first == ALONE);
    if is_alone && env::args_os().nth(2).is_some_and(|second| second == CHECK) {
        process::exit(i32::from(!page::is_there()));
    }
    if is_alone {
        let _ = page::run(LOGIN_PAGE);
    }
    is_alone
}

/// Looks in another process, because what was loaded once stays loaded.
pub fn has_webview() -> bool {
    let looked = env::current_exe().and_then(|program| {
        Command::new(program)
            .args([ALONE, CHECK])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    });
    // If even that doesn't work, opening the window tells why.
    looked.map_or(true, |status| status.success())
}

/// Brings the open window to the front.
pub fn show_open() {
    tell(SHOW);
}

/// Hides the open window, because the app is quitting.
pub fn hide_open() {
    tell(HIDE);
}

fn tell(what: &str) {
    if let Some(window) = open().as_mut() {
        let _ = writeln!(window, "{what}");
    }
}

fn open() -> MutexGuard<'static, Option<ChildStdin>> {
    lock(&OPEN)
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    const PAGE: &str = "TANDEM_TRIAL_PAGE";

    #[test]
    #[ignore = "not a test, the next one starts it as a program"]
    fn program() {
        if let Ok(address) = env::var(PAGE) {
            page::run(&address).unwrap();
        }
    }

    /// See `trial` for how to run it. It needs WebKitGTK.
    #[test]
    #[ignore = "opens a window"]
    fn a_page_hands_over_its_login_and_leads_nowhere_else() {
        assert!(page::is_there());
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = door.local_addr().unwrap().port();
        let (asked, was_asked) = mpsc::channel();
        // Logs in after a moment, then wants to go to a page that isn't Roblox's.
        let script = "setTimeout(() => { document.cookie = 'no=1'; fetch('/login'); }, 300);\
                      setTimeout(() => { location = 'http://localhost:PORT/elsewhere'; }, 1200);";
        let script = script.replace("PORT", &port.to_string());
        thread::spawn(move || {
            for mut client in door.incoming().flatten() {
                let mut request = [0; 2048];
                let read = client.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let cookie = match &*path {
                    "/login" => "Set-Cookie: .ROBLOSECURITY=made-up; Path=/; HttpOnly\r\n",
                    _ => "",
                };
                let page = format!("<title>x</title><script>{script}</script>");
                let _ = write!(
                    client,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{cookie}Connection: close\r\n\
                     Content-Length: {}\r\n\r\n{page}",
                    page.len()
                );
                let _ = asked.send(path);
            }
        });

        let (_, module) = module_path!().split_once("::").unwrap();
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", &format!("{module}::program"), "--ignored"])
            .arg("--nocapture")
            .env(PAGE, format!("http://127.0.0.1:{port}/"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut talks = child.stdin.take().unwrap();
        let (line, lines) = mpsc::channel();
        let said = child.stdout.take().unwrap();
        thread::spawn(move || {
            for one in BufReader::new(said).lines().map_while(Result::ok) {
                let _ = line.send(one);
            }
        });
        let expect = |what: &str| {
            loop {
                let one = lines.recv_timeout(OPENS_WITHIN).expect(what);
                // The first one shares its line with the name of the test.
                if one.ends_with(what) {
                    break;
                }
            }
        };
        expect(READY);
        expect("cookie made-up");

        // It was sent back to the start instead.
        let within = Duration::from_secs(10);
        let paths: Vec<String> = (0..4)
            .filter_map(|_| was_asked.recv_timeout(within).ok())
            .filter(|path| path != "/favicon.ico")
            .collect();
        assert_eq!(paths[..2], ["/", "/login"]);
        assert!(paths[2..].contains(&"/".to_owned()), "{paths:?}");
        writeln!(talks, "{HIDE}\n{SHOW}").unwrap();
        // The app is gone, so the window goes too.
        drop(talks);
        let status = child.wait().unwrap();
        assert!(status.success());
    }
}
