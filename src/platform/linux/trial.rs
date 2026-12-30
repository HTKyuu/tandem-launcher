//! What only shows with real windows and real programs. It takes the mouse and the
//! keyboard, so nobody should do it on their own desktop:
//!
//!     scripts/linux/on-a-screen.sh cargo test --lib -- \
//!         --ignored --test-threads 1 trial:: login_window::

use std::ffi::OsString;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{env, fs, mem};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt, CreateGCAux, CreateWindowAux, EventMask, PropMode, Rectangle,
    WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

use super::camera::Camera;
use super::processes::{self, add_for_test};
use super::quiet::{Client, show_leftovers, with_visible_window};
use super::runtimes::Kind;
use super::{folders, runtimes, visit, x11};
use crate::light;
use crate::link::Target;
use crate::model::automation::{Key, Spot};
use crate::model::{Runtime, Secret};
use crate::platform::Press;
use crate::platform::starting::{Launch, StartError};

/// Where the program with a window writes down what happens to it.
const SAYS: &str = "TANDEM_TRIAL_SAYS";
/// What the pretended Flatpak keeps locked as long as its app is open.
const LOCKS: &str = "TANDEM_TRIAL_LOCKS";
/// Set for a test that runs in folders of its own.
const HOME: &str = "TANDEM_TRIAL_HOME";
const WITHIN: Duration = Duration::from_secs(5);
/// Blue, green, red: a color nothing else has.
const COLOR: [u8; 3] = [0x20, 0x60, 0xc0];

fn wait(what: &str, look: impl Fn() -> bool) {
    let until = Instant::now() + WITHIN;
    while !look() {
        assert!(Instant::now() < until, "{what}");
        sleep(Duration::from_millis(20));
    }
}

fn whole_name(name: &str) -> String {
    // Without the crate.
    let (_, module) = module_path!().split_once("::").unwrap();
    format!("{module}::{name}")
}

fn this_test(name: &str) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command.args(["--exact", &whole_name(name), "--ignored", "--nocapture"]);
    command
}

/// A program with a window, as Roblox is one.
struct Trial {
    child: Child,
    says: PathBuf,
    _folder: tempfile::TempDir,
}

impl Trial {
    fn start() -> Trial {
        Trial::start_as(Kind::Cordial)
    }

    fn start_as(kind: Kind) -> Trial {
        let folder = tempfile::tempdir().unwrap();
        let says = folder.path().join("says");
        fs::write(&says, "").unwrap();
        let child = this_test("program").env(SAYS, &says).spawn().unwrap();
        let trial = Trial {
            child,
            says,
            _folder: folder,
        };
        trial.expect("open");
        add_for_test(trial.pid(), kind);
        wait("it has no window", || trial.is_visible());
        trial
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn client(&self) -> Client {
        Client::open(self.pid()).unwrap()
    }

    fn is_visible(&self) -> bool {
        with_visible_window(&[self.pid()]) == [self.pid()]
    }

    fn window(&self) -> u32 {
        self.client().windows()[0].number
    }

    fn is_in_front(&self) -> bool {
        x11::with(|x| x.front()).unwrap() == Some(self.window())
    }

    fn said(&self) -> Vec<String> {
        let text = fs::read_to_string(&self.says).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    fn expect(&self, line: &str) {
        let what = format!("it never said {line}");
        wait(&what, || self.said().iter().any(|said| said == line));
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
#[ignore = "not a test, others start it as a program"]
fn program() {
    let Some(says) = env::var_os(SAYS) else {
        return;
    };
    let mut says = fs::File::options().append(true).open(says).unwrap();
    let _locked = env::var_os(LOCKS).map(locked);
    let (x, screen) = x11rb::connect(None).unwrap();
    let screen = &x.setup().roots[screen];
    let atom = |name: &str| x.intern_atom(false, name.as_bytes()).unwrap().reply();
    let (protocols, delete) = (
        atom("WM_PROTOCOLS").unwrap().atom,
        atom("WM_DELETE_WINDOW").unwrap().atom,
    );
    let (window, brush) = (x.generate_id().unwrap(), x.generate_id().unwrap());
    let listens = EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY;
    let looks = CreateWindowAux::new().event_mask(listens);
    x.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        screen.root,
        120,
        90,
        640,
        480,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &looks,
    )
    .unwrap();
    x.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"trial\0Trial\0",
    )
    .unwrap();
    x.change_property32(
        PropMode::REPLACE,
        window,
        protocols,
        AtomEnum::ATOM,
        &[delete],
    )
    .unwrap();
    let color = u32::from_be_bytes([0, COLOR[2], COLOR[1], COLOR[0]]);
    x.create_gc(brush, window, &CreateGCAux::new().foreground(color))
        .unwrap();
    x.map_window(window).unwrap();
    x.flush().unwrap();
    writeln!(says, "open").unwrap();
    loop {
        match x.wait_for_event().unwrap() {
            Event::KeyPress(key) => writeln!(says, "key {}", key.detail).unwrap(),
            Event::KeyRelease(key) => writeln!(says, "key up {}", key.detail).unwrap(),
            Event::ButtonPress(at) => {
                writeln!(says, "click {} {}", at.event_x, at.event_y).unwrap();
            }
            Event::ButtonRelease(_) => writeln!(says, "click up").unwrap(),
            Event::ConfigureNotify(now) => {
                writeln!(says, "size {} {}", now.width, now.height).unwrap();
            }
            Event::ClientMessage(message) if message.data.as_data32()[0] == delete => {
                writeln!(says, "closed").unwrap();
                return;
            }
            Event::Expose(_) => {
                let all = Rectangle {
                    x: 0,
                    y: 0,
                    width: 4000,
                    height: 4000,
                };
                x.poly_fill_rectangle(window, brush, &[all]).unwrap();
                x.flush().unwrap();
            }
            _ => {}
        }
    }
}

/// As Flatpak does it. It goes with the process.
fn locked(path: OsString) -> fs::File {
    let mut open = fs::File::options();
    let file = open
        .read(true)
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    // SAFETY: it is made of nothing but numbers.
    let mut lock: libc::flock = unsafe { mem::zeroed() };
    lock.l_type = libc::F_RDLCK as _;
    // SAFETY: the file and `lock` are there during the call.
    let taken = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) };
    assert_eq!(taken, 0);
    file
}

#[test]
#[ignore = "takes the focus, see above"]
fn a_window_is_hidden_and_comes_back() {
    if !is_in_own_folders("a_window_is_hidden_and_comes_back") {
        return;
    }
    // The app has made it long before.
    fs::create_dir_all(folders::data().join(crate::IDENTIFIER)).unwrap();
    let other = Trial::start();
    let trial = Trial::start();
    trial.client().hide();
    wait("it is still there", || !trial.is_visible());
    assert!(other.is_visible());

    // In the taskbar and not in the way.
    x11::with(|x| x.activate(other.window())).unwrap();
    wait("the other isn't in front", || other.is_in_front());
    trial.client().put_back();
    wait("it isn't back", || trial.is_visible());
    sleep(Duration::from_millis(300));
    assert!(other.is_in_front());
    assert!(trial.client().windows()[0].is_minimized);

    trial.client().show();
    wait("it isn't in front", || trial.is_in_front());
    assert!(trial.client().windows()[0].is_shown);

    // One that is minimized is hidden as well, also from the taskbar.
    x11::with(|x| x.minimize(trial.window())).unwrap();
    wait("it isn't minimized", || {
        trial.client().windows()[0].is_minimized
    });
    trial.client().hide();
    wait("it is still in the taskbar", || !trial.is_visible());

    // As after a crash.
    assert_eq!(show_leftovers(), [trial.pid()]);
    wait("it was forgotten", || trial.is_visible());
    assert!(show_leftovers().is_empty());
}

#[test]
#[ignore = "takes the focus and the mouse, see above"]
fn keys_and_clicks_arrive_and_everything_is_as_before() {
    let other = Trial::start();
    let trial = Trial::start();
    let mouse = || x11::with(|x| x.mouse()).unwrap().0;
    let idle = x11::with(|x| x.idle_key()).unwrap().unwrap();
    // The settings of GNOME and KDE.
    assert_ne!(idle, 191);
    let (idle_down, idle_up) = (format!("key {idle}"), format!("key up {idle}"));
    for was_hidden in [true, false] {
        match was_hidden {
            true => trial.client().hide(),
            false => trial.client().show(),
        }
        wait("it isn't ready", || trial.is_visible() != was_hidden);
        x11::with(|x| x.activate(other.window())).unwrap();
        wait("the other isn't in front", || other.is_in_front());
        fs::write(&trial.says, "").unwrap();
        let before = (mouse(), trial.client().window_size());

        let presses = [
            Press::Key(Key::Letter('w')),
            Press::Click(Spot::from((400., 315.))),
            Press::Key(Key::Space),
        ];
        assert!(visit::visit(&trial.client(), &presses, &Mutex::default()));

        let said = trial.said();
        let said: Vec<&str> = said
            .iter()
            .map(String::as_str)
            .filter(|line| !line.starts_with("size"))
            .collect();
        let expected = [
            &*idle_down,
            &*idle_up,
            "key 25",
            "key up 25",
            "click 400 315",
            "click up",
            &*idle_down,
            &*idle_up,
            "key 65",
            "key up 65",
        ];
        assert_eq!(said, expected, "hidden: {was_hidden}");
        wait("the other isn't in front again", || other.is_in_front());
        assert!(!other.said().iter().any(|line| line.starts_with("key")));
        wait("it isn't as before", || trial.is_visible() != was_hidden);
        wait("it has another size", || {
            (mouse(), trial.client().window_size()) == before
        });
    }
}

#[test]
#[ignore = "changes the size of a window, see above"]
fn a_picture_shows_the_window_in_the_size_for_clicks() {
    let trial = Trial::start();
    // It may lie behind another one.
    let other = Trial::start();
    let before = trial.client().window_size();
    let camera = Camera::default();
    let clients = || [(7, trial.client())];
    let (user_id, picture) = camera.picture(camera.round(), &clients()).unwrap();
    assert_eq!(user_id, 7);
    assert_eq!((picture.width, picture.height), (800, 630));
    sleep(Duration::from_millis(200));
    let (_, picture) = camera.picture(camera.round(), &clients()).unwrap();
    let middle = (picture.height / 2 * picture.width + picture.width / 2) as usize * 4;
    assert_eq!(picture.bgra[middle..middle + 3], COLOR);

    let old = camera.round();
    camera.end();
    assert!(camera.picture(old, &clients()).is_none());
    wait("it kept the size", || {
        trial.client().window_size() == before
    });
    assert!(other.is_visible());
}

#[test]
#[ignore = "changes the size of a window, see above"]
fn a_picture_of_sober_needs_the_same_as_its_keys() {
    let trial = Trial::start_as(Kind::Sober);
    let before = trial.client().window_size();
    let camera = Camera::default();
    let taken = camera.picture(camera.round(), &[(7, trial.client())]);
    assert_eq!(taken.is_some(), super::sober::ALLOWS_PRESSES);
    if taken.is_none() {
        assert_eq!(trial.client().window_size(), before);
    }
    camera.end();
}

#[test]
#[ignore = "opens a window, see above"]
fn closing_asks_the_window_first() {
    let trial = Trial::start();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(processes::close(trial.pid()));
    trial.expect("closed");
}

/// Makes a program that knows by its path whether it is open already, as the real one
/// does. Then it only ends, because the one that is open got the link.
fn make_mocktail(to: &Path) {
    const CODE: &str = r#"
        #include <fcntl.h>
        #include <libgen.h>
        #include <stdio.h>
        #include <stdlib.h>
        #include <string.h>
        #include <sys/file.h>
        #include <sys/wait.h>
        #include <unistd.h>
        int main(int count, char **said) {
            char path[4096] = {0}, lock[8192], window[8192];
            if (readlink("/proc/self/exe", path, sizeof path - 1) < 1) return 9;
            snprintf(window, sizeof window, "%s_window", path);
            for (char *at = path; *at; at++) if (*at == '/') *at = '.';
            snprintf(lock, sizeof lock, "%s/%s", getenv("XDG_RUNTIME_DIR"), strrchr(path, 0) - (strlen(path) > 200 ? 200 : strlen(path)));
            int file = open(lock, O_CREAT | O_RDWR | O_CLOEXEC, 0600);
            if (file < 0) return 8;
            if (flock(file, LOCK_EX | LOCK_NB)) return 0;
            pid_t child = fork();
            if (!child) {
                said[0] = window;
                execv(window, said);
                _exit(7);
            }
            int how = 0;
            waitpid(child, &how, 0);
            return WEXITSTATUS(how);
        }
    "#;
    let code = to.with_extension("c");
    fs::write(&code, CODE).unwrap();
    let made = Command::new("cc").arg("-o").args([to, &code]).status();
    assert!(made.unwrap().success());
}

/// Runs a test again in folders of its own, where `flatpak`, `cordial-shell` and
/// `mocktail` only pretend. True in the one that then does the work.
fn is_in_own_folders(name: &str) -> bool {
    if env::var_os(HOME).is_some() {
        return true;
    }
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    for name in ["bin", "home", "run"] {
        fs::create_dir(at(name)).unwrap();
    }
    let program = |name: &str, text: &str| {
        let path = at("bin").join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    let window = format!(
        "export {SAYS}=\"${HOME}/says\"; echo > \"${SAYS}\"\n\
         exec '{}' --exact {} --ignored\n",
        env::current_exe().unwrap().display(),
        whole_name("program"),
    );
    // It notes what is open just as the real one.
    let flatpak = format!(
        "#!/bin/sh\n\
         for app in \"$@\"; do case $app in run|-*) ;; *) break ;; esac; done\n\
         mine=\"$XDG_RUNTIME_DIR/.flatpak/$$\"; mkdir -p \"$mine\"\n\
         printf '[Application]\\nname=%s\\n[Instance]\\ninstance-path=%s/.var/app/%s\\n' \
         \"$app\" \"$HOME\" \"$app\" > \"$mine/info\"\n\
         printf '%s\\n' \"$HOME\" \"$@\" > \"${HOME}/arguments\"\n\
         echo $$ > \"$mine/pid\"; export {LOCKS}=\"$mine/.ref\"\n{window}"
    );
    program("flatpak", &flatpak);
    let cordial = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"X11=$CORDIAL_X11\" \"$@\" > \"${HOME}/arguments\"\n\
         [ -n \"$WAYLAND_DISPLAY\" ] || exit 3\n{window}"
    );
    program("cordial-shell", &cordial);
    let mocktail = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$XDG_DATA_HOME\" \"$MOCKTAIL_USE_LIBSECRET\" \"$SDL_VIDEODRIVER\" \
         \"$MOCKTAIL_COOKIE_FILE\" \"$@\" > \"${HOME}/arguments\"\n{window}"
    );
    program("mocktail_window", &mocktail);
    make_mocktail(&at("bin").join("mocktail"));
    let path = format!("{}:{}", at("bin").display(), env::var("PATH").unwrap());
    let output = this_test(name)
        .env(HOME, folder.path())
        .env("HOME", at("home"))
        .env("XDG_RUNTIME_DIR", at("run"))
        .env("PATH", path)
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("FLATPAK_USER_DIR")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("1 passed"), "{said}\n{errors}");
    false
}

fn arguments() -> Vec<String> {
    let file = Path::new(&env::var_os(HOME).unwrap()).join("arguments");
    let text = fs::read_to_string(file).unwrap();
    text.lines().map(str::to_owned).collect()
}

fn launch(user_id: u64) -> Launch {
    Launch {
        user_id,
        target: Target {
            place_id: Some(1818),
            ..Target::default()
        },
        link: Secret::new("roblox-player:1+gameinfo:the-ticket"),
        files: light::Start {
            vulkan: false,
            potato: true,
            fps: Some(30),
            muted: true,
            save_ram: false,
        },
        one_core: false,
    }
}

fn files_of_app(app: &str) -> PathBuf {
    let apps = folders::own().join(".local/share/flatpak/app");
    apps.join(app).join("current/active/files")
}

fn install(app: &str) -> PathBuf {
    let apps = folders::own().join(".local/share/flatpak/app");
    fs::create_dir_all(apps.join(app).join("current/active")).unwrap();
    folders::own().join(".var/app").join(app)
}

#[tokio::test]
#[ignore = "opens a window, see above"]
async fn sober_opens_and_closes() {
    if !is_in_own_folders("sober_opens_and_closes") {
        return;
    }
    runtimes::choose(Runtime::Sober);
    let start = async |user_id| processes::start(&launch(user_id)).await;
    assert_eq!(start(1).await.err(), Some(StartError::NotInstalled));
    let files = install("org.vinegarhq.Sober");
    runtimes::choose(Runtime::Auto);
    let error = start(1).await.err();
    assert!(matches!(error, Some(StartError::Because(text)) if text.contains("Open Sober once")));

    fs::create_dir_all(files.join("data/sober/packages")).unwrap();
    fs::write(files.join("data/sober/packages/roblox"), "large").unwrap();
    fs::write(files.join("data/sober/cookies"), "of the person").unwrap();
    let client = start(1).await.unwrap();
    assert_eq!(processes::clients().await.unwrap(), [client.pid]);
    wait("it has no window", || {
        with_visible_window(&[client.pid]) == [client.pid]
    });
    let said = arguments();
    assert_eq!(said[1..3], ["run", "--user"]);
    let end = ["org.vinegarhq.Sober", "roblox-player:1+gameinfo:the-ticket"];
    assert_eq!(said[said.len() - 2..], end);

    // What the person has in their own Sober stays theirs.
    let own = folders::own();
    let its_home = PathBuf::from(&said[0]);
    let read = |path: &Path| fs::read_to_string(path).unwrap();
    assert_ne!(its_home, own);
    let its = its_home.join(".var/app/org.vinegarhq.Sober/data/sober");
    assert_eq!(read(&its.join("packages/roblox")), "large");
    assert!(!its.join("cookies").exists());
    fs::write(its.join("cookies"), "of the account").unwrap();
    // This one would need a network of its own.
    if super::network::missing().is_some() {
        assert!(matches!(start(2).await, Err(StartError::Because(_))));
    }
    processes::close(client.pid).await;
    wait("a login stayed", || !its.join("cookies").exists());
    // What Flatpak noted about the last one is still there.
    let again = start(1).await.unwrap();
    processes::close(again.pid).await;
    runtimes::forget(1);
    assert!(!its_home.exists());
    assert!(processes::clients().await.unwrap().is_empty());
    assert_eq!(read(&files.join("data/sober/cookies")), "of the person");
}

#[tokio::test]
#[ignore = "opens a window, see above"]
async fn cordial_opens_and_closes() {
    if !is_in_own_folders("cordial_opens_and_closes") {
        return;
    }
    runtimes::choose(Runtime::Cordial);
    let start = async || processes::start(&launch(5)).await;
    let error = start().await.err();
    assert!(matches!(error, Some(StartError::Because(text)) if text.contains("Wayland")));

    // From here on it was logged in once. The one that pretends ends with 3.
    runtimes::signed_in(5, true);
    let error = start().await.err();
    assert!(matches!(error, Some(StartError::Because(text)) if text.contains("already open")));
    let link = "roblox://experiences/start?placeId=1818";
    let expected = ["X11=1", "--profile", "tandem-5", "--play", link];
    assert_eq!(arguments(), expected);
    assert!(processes::clients().await.unwrap().is_empty());

    // SAFETY: nothing else of this process looks at it now.
    unsafe { env::set_var("WAYLAND_DISPLAY", "trial") };
    let client = start().await.unwrap();
    assert!(client.first.is_none());
    assert_eq!(processes::clients().await.unwrap(), [client.pid]);
    processes::close(client.pid).await;
    assert!(processes::clients().await.unwrap().is_empty());
    let profile = folders::data().join("cordial/profiles/tandem-5");
    assert!(profile.join("flags.json").is_file());
    runtimes::forget(5);
    assert!(!profile.exists());

    runtimes::signed_in(5, false);
    let client = start().await.unwrap();
    assert!(client.first.is_some());
    assert_eq!(arguments()[0], "X11=");
    processes::close(client.pid).await;
}

#[tokio::test]
#[ignore = "opens a window, see above"]
async fn nightcap_opens_several_accounts() {
    if !is_in_own_folders("nightcap_opens_several_accounts") {
        return;
    }
    runtimes::choose(Runtime::Nightcap);
    let start = async |user_id| processes::start(&launch(user_id)).await;
    assert_eq!(start(1).await.err(), Some(StartError::NotInstalled));
    // Only this tells that the program is Nightcap.
    let folder = PathBuf::from(env::var_os(HOME).unwrap());
    let entries = folder.join("share/applications");
    fs::create_dir_all(&entries).unwrap();
    fs::write(entries.join("io.github.CoderDayton.nightcap.desktop"), "").unwrap();
    let own = folders::data().join("mocktail");
    fs::create_dir_all(own.join("auth")).unwrap();
    fs::write(own.join("auth/roblox.cookie"), "of the person").unwrap();
    // SAFETY: nothing else of this process looks at it now.
    unsafe { env::set_var("MOCKTAIL_COOKIE_FILE", own.join("auth/roblox.cookie")) };

    let client = start(1).await.unwrap();
    assert!(client.first.unwrap().contains("Nightcap window"));
    let said = arguments();
    let link = "roblox://experiences/start?placeId=1818";
    assert_eq!(said[1..], ["0", "x11", "", link]);
    let its = PathBuf::from(&said[0]).join("mocktail");
    assert!(!its.starts_with(&own) && !its.join("auth").exists());
    let flags = fs::read_to_string(its.join("../../config/mocktail/fflags.json")).unwrap();
    assert!(flags.contains("FFlagDebugSkyGray"));
    let error = start(1).await.err();
    assert!(matches!(error, Some(StartError::Because(text)) if text.contains("still open")));
    let other = start(2).await.unwrap();
    assert_ne!(arguments()[0], said[0]);
    assert_eq!(processes::clients().await.unwrap(), [client.pid, other.pid]);
    processes::close(other.pid).await;
    assert_eq!(processes::clients().await.unwrap(), [client.pid]);

    // Nobody could log in if its window was hidden.
    let window = Client::open(client.pid).unwrap();
    assert!(window.windows().is_empty());
    window.hide();
    fs::create_dir_all(its.join("auth")).unwrap();
    fs::write(its.join("auth/roblox.cookie"), "of the account").unwrap();
    wait("it was hidden", || {
        with_visible_window(&[client.pid]) == [client.pid]
    });
    window.hide();
    wait("it wasn't hidden", || {
        with_visible_window(&[client.pid]).is_empty()
    });
    processes::close(client.pid).await;

    // It has logged in, but as somebody else.
    runtimes::signed_in(1, true);
    let client = start(1).await.unwrap();
    assert!(client.first.is_none());
    processes::close(client.pid).await;
    runtimes::signed_in(1, false);
    let client = start(1).await.unwrap();
    assert!(client.first.is_some());
    processes::close(client.pid).await;
    runtimes::forget(1);
    assert!(!its.exists());
    assert!(own.join("auth/roblox.cookie").exists());
}

#[tokio::test]
#[ignore = "opens a window, see above"]
async fn mocktail_opens_from_flatpak_and_closes() {
    if !is_in_own_folders("mocktail_opens_from_flatpak_and_closes") {
        return;
    }
    runtimes::choose(Runtime::Mocktail);
    let files = install("space.bigrat.mocktail");
    fs::create_dir_all(files.join("data/mocktail/payloads/one")).unwrap();
    fs::write(files.join("data/mocktail/current.json"), "one").unwrap();
    let mut to_home = launch(3);
    to_home.target.place_id = None;
    let client = processes::start(&to_home).await.unwrap();
    // Without its program nobody knows whether it opens twice.
    let error = processes::start(&launch(4)).await.err();
    assert!(matches!(error, Some(StartError::Because(text)) if text.contains("only opens once")));
    let said = arguments();
    assert_ne!(PathBuf::from(&said[0]), folders::own());
    assert_eq!(said[1..3], ["run", "--user"]);
    assert!(said.contains(&"--env=MOCKTAIL_USE_LIBSECRET=0".into()));
    // Mocktail doesn't know the word that Nightcap needs.
    assert_eq!(said.last().unwrap(), "space.bigrat.mocktail");
    let its = Path::new(&said[0]).join(".var/app/space.bigrat.mocktail/data/mocktail");
    assert!(its.join("payloads/one").is_dir() && its.join("current.json").is_file());
    // As if the person had logged in.
    fs::create_dir_all(its.join("auth")).unwrap();
    fs::write(its.join("auth/roblox.cookie"), "of the account").unwrap();
    wait("it has no window", || {
        with_visible_window(&[client.pid]) == [client.pid]
    });
    processes::close(client.pid).await;
    assert!(processes::clients().await.unwrap().is_empty());

    let bin = files_of_app("space.bigrat.mocktail").join("bin");
    fs::create_dir_all(&bin).unwrap();
    make_mocktail(&bin.join("mocktail"));
    let mut pids = Vec::new();
    for user_id in [3, 4] {
        pids.push(processes::start(&launch(user_id)).await.unwrap().pid);
        let said = arguments();
        let its = Path::new(&said[0]).join(".var/app/space.bigrat.mocktail/program/bin/mocktail");
        assert!(its.is_file());
        assert!(said.contains(&format!("--command={}", its.display())));
    }
    let error = processes::start(&launch(3)).await.err();
    assert!(matches!(error, Some(StartError::Because(text)) if text.contains("still open")));
    assert_eq!(processes::clients().await.unwrap(), pids);
    for pid in pids {
        processes::close(pid).await;
    }
}
