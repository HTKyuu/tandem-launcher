//! Keeps `state.json` (accounts, games, settings) and `sessions.json` (the
//! session cookies, encrypted for this user of the computer) in one folder.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::model::{Saved, Secret};
use crate::platform::vault::{self, protect, unprotect};

const SAVE_TRIES: usize = 5;
const SAVE_EVERY: Duration = Duration::from_millis(300);

/// Tries it a few times if it fails, because another program may block the file
/// for a moment. Blocks meanwhile.
pub fn with_retries<T>(save: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 1;
    loop {
        match save() {
            Err(_) if tries < SAVE_TRIES => tries += 1,
            result => return result,
        }
        thread::sleep(SAVE_EVERY);
    }
}

pub struct Store {
    files: Mutex<Files>,
    /// See `vault::is_locked`.
    is_locked: fn() -> bool,
}

struct Files {
    state: DataFile<Saved>,
    /// User id to the base64 of the encrypted cookie.
    sessions: DataFile<BTreeMap<u64, String>>,
}

impl Store {
    /// Loads what is in `dir`. Never fails: what can't be loaded starts empty.
    pub fn open(dir: &Path) -> Store {
        Store::with(dir, vault::is_locked)
    }

    fn with(dir: &Path, is_locked: fn() -> bool) -> Store {
        // If this fails, so does every later write, and that one is reported.
        let _ = fs::create_dir_all(dir);
        Store {
            files: Mutex::new(Files {
                state: DataFile::load(dir.join("state.json")),
                sessions: DataFile::load(dir.join("sessions.json")),
            }),
            is_locked,
        }
    }

    pub fn saved(&self) -> Saved {
        self.files().state.value.clone()
    }

    /// Also how often it was changed since the start, so that of two copies the
    /// newer one can be told.
    pub fn saved_and_revision(&self) -> (Saved, u64) {
        let files = self.files();
        (files.state.value.clone(), files.state.revision)
    }

    /// Changes the saved data. `f` must not call back into the store.
    pub fn update(&self, f: impl FnOnce(&mut Saved)) -> io::Result<()> {
        self.files().state.update(f)
    }

    /// Whether the system doesn't let the app read its logins. They are still there
    /// then. Blocks while the system asks the person, like all that has to do with
    /// sessions.
    pub fn is_locked(&self) -> bool {
        self.unlock(false);
        (self.is_locked)()
    }

    pub fn set_session(&self, user_id: u64, secret: &Secret) -> io::Result<()> {
        // Before the files are taken, or the window would wait for the person too.
        self.unlock(true);
        self.files().set_session(user_id, secret)
    }

    /// None if there is no session or it can't be decrypted.
    pub fn session(&self, user_id: u64) -> Option<Secret> {
        self.unlock(false);
        self.files().session(user_id)
    }

    /// Replaces the account's session if it still is `old`. False if it isn't:
    /// then the person logged in again or removed the account.
    pub fn renew_session(&self, user_id: u64, old: &Secret, new: &Secret) -> io::Result<bool> {
        self.unlock(false);
        let mut files = self.files();
        if files.session(user_id).as_ref() != Some(old) {
            return Ok(false);
        }
        files.set_session(user_id, new)?;
        Ok(true)
    }

    /// Like `update`, but only while `session` is still the account's one.
    /// False if it isn't, or if nobody can tell: one that can't be read isn't gone.
    pub fn update_if_session(
        &self,
        user_id: u64,
        session: Option<&Secret>,
        f: impl FnOnce(&mut Saved),
    ) -> io::Result<bool> {
        if session.is_none() && self.is_locked() {
            return Ok(false);
        }
        self.unlock(false);
        let mut files = self.files();
        if files.session(user_id).as_ref() != session {
            return Ok(false);
        }
        files.state.update(f)?;
        Ok(true)
    }

    /// Removes the account and its session.
    pub fn forget(&self, user_id: u64) -> io::Result<()> {
        let mut files = self.files();
        // The session goes first: if the second write fails, the account is
        // still listed and can be removed again, and no cookie is left behind.
        files.sessions.update(|sessions| {
            sessions.remove(&user_id);
        })?;
        files.state.update(|saved| {
            saved.accounts.retain(|account| account.user_id != user_id);
            saved.settings.selected.retain(|&id| id != user_id);
            for automation in &mut saved.settings.automations {
                automation.users.retain(|&id| id != user_id);
            }
        })
    }

    /// See `vault::unlock`.
    fn unlock(&self, make: bool) {
        let has_logins = !self.files().sessions.value.is_empty();
        vault::unlock(make, has_logins);
    }

    fn files(&self) -> MutexGuard<'_, Files> {
        // A panic can't leave a half-made change behind, see `DataFile::update`.
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Files {
    fn set_session(&mut self, user_id: u64, secret: &Secret) -> io::Result<()> {
        let encrypted = BASE64.encode(protect(secret.expose().as_bytes())?);
        self.sessions.update(|sessions| {
            sessions.insert(user_id, encrypted);
        })
    }

    fn session(&self, user_id: u64) -> Option<Secret> {
        let encrypted = BASE64.decode(self.sessions.value.get(&user_id)?).ok()?;
        // The errors are dropped on purpose: they could carry the plain text.
        let plain = unprotect(&encrypted).ok()?;
        String::from_utf8(plain).ok().map(Secret::new)
    }
}

/// One JSON file and its content in memory.
struct DataFile<T> {
    path: PathBuf,
    value: T,
    /// Grows with every change.
    revision: u64,
    /// False if the file holds something that a write would destroy.
    writable: bool,
}

impl<T: Clone + Default + Serialize + DeserializeOwned> DataFile<T> {
    fn load(path: PathBuf) -> DataFile<T> {
        let (value, writable) = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(value) => (value, true),
                Err(_) => (T::default(), set_aside(&path).is_ok()),
            },
            Err(error) => (T::default(), error.kind() == io::ErrorKind::NotFound),
        };
        DataFile {
            path,
            value,
            revision: 0,
            writable,
        }
    }

    /// Writes the changed content and keeps it only if that worked.
    fn update(&mut self, f: impl FnOnce(&mut T)) -> io::Result<()> {
        if !self.writable {
            return Err(io::Error::other(format!(
                "{} could not be loaded, so it is not overwritten",
                self.path.display()
            )));
        }
        let mut next = self.value.clone();
        f(&mut next);
        write_replacing(&self.path, &serde_json::to_vec_pretty(&next)?)?;
        self.value = next;
        self.revision += 1;
        Ok(())
    }
}

/// Renames a damaged file to `name.bad.json`, or `name.bad.2.json` and so on, so
/// that no earlier copy is lost.
fn set_aside(path: &Path) -> io::Result<()> {
    let mut target = path.with_extension("bad.json");
    let mut number = 1;
    while target.try_exists()? {
        number += 1;
        target = path.with_extension(format!("bad.{number}.json"));
    }
    fs::rename(path, target)
}

/// Writes a temporary file and then puts it in the old one's place, so a crash
/// leaves either the old content or the new one.
fn write_replacing(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("json.tmp");
    let mut file = File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::automation::{Automation, Every, Key, Step};
    use crate::model::preset::{ItemId, Preset};
    use crate::model::{Account, Game, Saved, Secret, Server, Settings, Style, Theme, Windows};
    use crate::model::{Closing, FpsCap, MemoryWarning, Runtime, StartCooldown};
    use std::fs;
    #[cfg(windows)]
    use std::fs::OpenOptions;
    #[cfg(windows)]
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;
    use tempfile::tempdir;

    const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE-THIS.--fake-test-cookie-1234567890";

    fn account(user_id: u64) -> Account {
        Account {
            user_id,
            name: format!("user{user_id}"),
            display_name: format!("User {user_id}"),
            avatar_url: None,
            needs_login: false,
        }
    }

    fn automation(users: &[u64]) -> Automation {
        Automation {
            id: 1,
            name: "Claim coins".into(),
            on_since: Some(1_766_500_000_000),
            every: Every::Five,
            steps: vec![Step::Key(Key::Space), Step::Wait(2), Step::Click(None)],
            users: users.to_vec(),
        }
    }

    /// True if any file in the folder holds `needle` somewhere in its bytes.
    fn folder_contains(dir: &Path, needle: &str) -> bool {
        fs::read_dir(dir).unwrap().any(|entry| {
            let bytes = fs::read(entry.unwrap().path()).unwrap();
            bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
        })
    }

    #[test]
    fn settings_survive_reopen() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        store
            .update(|saved| {
                saved.accounts.push(account(1));
                saved.games.push(Game {
                    place_id: 10,
                    universe_id: 20,
                    name: "Game".into(),
                    icon_url: Some("https://example.invalid/i.png".into()),
                    servers: vec![Server {
                        id: 1,
                        name: "Farm".into(),
                        place_id: 11,
                        link_code: "123".into(),
                    }],
                });
                saved.settings = Settings {
                    theme: Theme::Light,
                    style: Style::Plain,
                    same_server: true,
                    players_open: false,
                    selected: vec![1],
                    last_place: Some(10),
                    last_server: Some(1),
                    windows: Windows::OnlyMain,
                    muted: true,
                    start_cooldown: StartCooldown::Ten,
                    closing: Closing::Exit,
                    transparency: 30,
                    potato_graphics: true,
                    rejoin: true,
                    automations: vec![automation(&[1])],
                    presets: vec![Preset {
                        id: 1,
                        name: "Street".into(),
                        items: vec![ItemId::Asset(5), ItemId::Bundle(6)],
                    }],
                    fps_cap: FpsCap::Fps60,
                    ram_limit: None,
                    save_ram: false,
                    one_core: true,
                    memory_warning: MemoryWarning::Mb3072,
                    streamer_mode: true,
                    developer_mode: true,
                    runtime: Runtime::Cordial,
                };
            })
            .unwrap();

        assert_eq!(Store::open(dir.path()).saved(), store.saved());
        assert_eq!(store.saved().settings.last_place, Some(10));
    }

    #[test]
    fn the_revision_tells_which_copy_is_newer() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        let revision = || store.saved_and_revision().1;
        assert_eq!(revision(), 0);
        store
            .update(|saved| saved.accounts.push(account(1)))
            .unwrap();
        assert_eq!(revision(), 1);
        assert!(store.update_if_session(1, None, |_| {}).unwrap());
        assert_eq!(revision(), 2);
        store.forget(1).unwrap();
        assert_eq!(revision(), 3);
        assert_eq!(store.saved_and_revision().0, store.saved());

        // A folder where the temporary file should go makes writes fail.
        fs::create_dir(dir.path().join("state.json.tmp")).unwrap();
        store.update(|saved| saved.accounts.clear()).unwrap_err();
        assert_eq!(revision(), 3);
    }

    #[test]
    fn defaults_when_nothing_saved() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("not").join("there yet");
        let saved = Store::open(&folder).saved();

        assert!(folder.is_dir());
        assert!(saved.accounts.is_empty());
        assert!(saved.games.is_empty());
        assert_eq!(
            saved.settings,
            Settings {
                theme: Theme::System,
                style: Style::Tone,
                same_server: false,
                players_open: true,
                selected: vec![],
                last_place: None,
                last_server: None,
                windows: Windows::HideAll,
                muted: true,
                start_cooldown: StartCooldown::One,
                closing: Closing::Tray,
                transparency: 0,
                potato_graphics: false,
                rejoin: false,
                automations: vec![],
                presets: vec![],
                fps_cap: FpsCap::Fps15,
                ram_limit: Some(150),
                save_ram: true,
                one_core: false,
                memory_warning: MemoryWarning::Mb2048,
                streamer_mode: false,
                developer_mode: false,
                runtime: Runtime::Auto,
            }
        );
    }

    #[test]
    fn saved_file_uses_camel_case_and_fills_in_missing_fields() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("state.json"),
            r#"{"accounts":[{"userId":7,"needsLogin":true}],"settings":{"theme":"dark","playersOpen":false}}"#,
        )
        .unwrap();
        let store = Store::open(dir.path());

        let saved = store.saved();
        assert_eq!(saved.accounts[0].user_id, 7);
        assert!(saved.accounts[0].needs_login);
        assert_eq!(saved.settings.theme, Theme::Dark);
        assert!(!saved.settings.players_open);
        assert_eq!(saved.settings.style, Style::Tone);
        assert!(!saved.settings.same_server);
        assert_eq!(saved.settings.windows, Windows::HideAll);
        assert_eq!(saved.settings.transparency, 0);
        assert!(!saved.settings.rejoin);
        assert_eq!(saved.settings.fps_cap, FpsCap::Fps15);
        assert_eq!(saved.settings.ram_limit, Some(150));
        assert!(saved.settings.save_ram && saved.settings.muted);
        assert!(!saved.settings.one_core);

        store.update(|_| {}).unwrap();
        let text = fs::read_to_string(dir.path().join("state.json")).unwrap();
        for wanted in [
            "\"userId\": 7",
            "\"theme\": \"dark\"",
            "\"style\": \"tone\"",
            "\"windows\": \"hideAll\"",
        ] {
            assert!(text.contains(wanted), "{wanted} missing in {text}");
        }
    }

    #[test]
    fn transparency_is_a_percentage_when_read() {
        for (written, read) in [
            ("-1", 0),
            ("0", 0),
            ("42", 42),
            ("99.5", 100),
            ("1e300", 100),
        ] {
            let json = format!(r#"{{"transparency":{written}}}"#);
            let settings: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(settings.transparency, read, "{written}");
        }
    }

    #[test]
    fn the_limits_of_hidden_accounts_are_possible_ones_when_read() {
        let read = |json: &str| serde_json::from_str::<Settings>(json).unwrap();
        for (written, fps) in [
            ("-1", 15),
            ("15", 15),
            ("30", 30),
            ("59.9", 60),
            ("240", 60),
        ] {
            let settings = read(&format!(r#"{{"fpsCap":{written}}}"#));
            assert_eq!(u32::from(settings.fps_cap), fps, "{written}");
        }
        for (written, mb) in [
            ("null", None),
            ("0", Some(100)),
            ("250", Some(250)),
            ("1e300", Some(500)),
        ] {
            let settings = read(&format!(r#"{{"ramLimit":{written}}}"#));
            assert_eq!(settings.ram_limit, mb, "{written}");
        }
        for (written, seconds) in [("-1", 1), ("1", 1), ("5", 5), ("9", 10), ("99", 10)] {
            let settings = read(&format!(r#"{{"startCooldown":{written}}}"#));
            assert_eq!(u32::from(settings.start_cooldown), seconds, "{written}");
        }
        for (written, mb) in [("0", 1536), ("1536", 1536), ("2048", 2048), ("9999", 3072)] {
            let settings = read(&format!(r#"{{"memoryWarning":{written}}}"#));
            assert_eq!(u32::from(settings.memory_warning), mb, "{written}");
        }
        let written = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(written["startCooldown"], 1);
        assert_eq!(written["memoryWarning"], 2048);
        assert_eq!(written["fpsCap"], 15);
        assert_eq!(written["ramLimit"], 150);
    }

    #[test]
    fn damaged_file_is_kept_and_defaults_load() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("state.json"), "{oops").unwrap();

        let store = Store::open(dir.path());

        assert_eq!(store.saved(), Saved::default());
        let kept = fs::read_to_string(dir.path().join("state.bad.json")).unwrap();
        assert_eq!(kept, "{oops");
    }

    #[test]
    fn damaged_sessions_are_kept_and_earlier_copies_stay() {
        let dir = tempdir().unwrap();
        for content in ["first", "second"] {
            fs::write(dir.path().join("sessions.json"), content).unwrap();
            let store = Store::open(dir.path());
            assert!(store.session(1).is_none());
            store.set_session(1, &Secret::new(COOKIE)).unwrap();
        }

        let read = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(read("sessions.bad.json"), "first");
        assert_eq!(read("sessions.bad.2.json"), "second");
    }

    #[test]
    fn a_login_that_the_system_keeps_locked_is_not_lost() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        store.update(|s| s.accounts.push(account(1))).unwrap();
        // What another key has encrypted.
        let file = dir.path().join("sessions.json");
        fs::write(&file, r#"{"1":"AAAA"}"#).unwrap();
        let expire = |saved: &mut Saved| saved.accounts[0].needs_login = true;

        let locked = Store::with(dir.path(), || true);
        assert!(locked.is_locked());
        assert_eq!(locked.session(1), None);
        assert!(!locked.update_if_session(1, None, expire).unwrap());
        assert!(!locked.saved().accounts[0].needs_login);
        assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"1":"AAAA"}"#);

        // If it isn't locked, it really is of no use anymore.
        let open = Store::with(dir.path(), || false);
        assert!(open.update_if_session(1, None, expire).unwrap());
        assert!(open.saved().accounts[0].needs_login);
    }

    // Only there a program can keep others from a file.
    #[cfg(windows)]
    #[test]
    fn unreadable_file_is_never_overwritten() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        let content = r#"{"accounts":[{"userId":7}]}"#;
        fs::write(&path, content).unwrap();

        // Nobody else may read the file while this handle is open.
        let blocker = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let store = Store::open(dir.path());
        drop(blocker);

        assert!(store.update(|s| s.accounts.push(account(1))).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
    }

    #[test]
    fn failed_write_leaves_the_state_unchanged() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        // A folder where the temporary file should go makes the write fail.
        fs::create_dir(dir.path().join("state.json.tmp")).unwrap();

        assert!(store.update(|s| s.accounts.push(account(1))).is_err());
        assert!(store.saved().accounts.is_empty());
    }

    #[test]
    fn simultaneous_updates_are_all_kept() {
        fn shared_between_threads<T: Send + Sync>() {}
        shared_between_threads::<Store>();

        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        thread::scope(|scope| {
            for user_id in 0..8 {
                let store = &store;
                scope.spawn(move || store.update(|s| s.accounts.push(account(user_id))));
            }
        });

        assert_eq!(store.saved().accounts.len(), 8);
        assert_eq!(Store::open(dir.path()).saved().accounts.len(), 8);
    }

    #[test]
    fn session_round_trip() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        assert!(store.session(1).is_none());

        store.set_session(1, &Secret::new(COOKIE)).unwrap();

        assert_eq!(store.session(1), Some(Secret::new(COOKIE)));
        assert_eq!(
            Store::open(dir.path()).session(1),
            Some(Secret::new(COOKIE))
        );
    }

    #[test]
    fn session_file_never_contains_the_cookie() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());

        store.set_session(1, &Secret::new(COOKIE)).unwrap();

        assert!(dir.path().join("sessions.json").is_file());
        assert!(!folder_contains(dir.path(), COOKIE));
        // Encrypted, not only encoded.
        assert!(!folder_contains(dir.path(), &BASE64.encode(COOKIE)));
    }

    #[test]
    fn undecryptable_session_is_none() {
        let dir = tempdir().unwrap();
        // Valid base64 that DPAPI never produced, and something that is no base64.
        fs::write(
            dir.path().join("sessions.json"),
            r#"{"1":"bm90IGVuY3J5cHRlZA==","2":"%%%"}"#,
        )
        .unwrap();
        let store = Store::open(dir.path());

        assert!(store.session(1).is_none());
        assert!(store.session(2).is_none());
    }

    #[test]
    fn forget_removes_account_and_session() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        store
            .update(|s| {
                s.accounts = vec![account(1), account(2)];
                s.settings.selected = vec![1, 2];
                s.settings.automations = vec![automation(&[2, 1]), automation(&[1])];
            })
            .unwrap();
        store.set_session(1, &Secret::new(COOKIE)).unwrap();
        store.set_session(2, &Secret::new("other")).unwrap();

        store.forget(1).unwrap();

        for store in [&store, &Store::open(dir.path())] {
            assert_eq!(store.saved().accounts, vec![account(2)]);
            assert_eq!(store.saved().settings.selected, vec![2]);
            let left = vec![automation(&[2]), automation(&[])];
            assert_eq!(store.saved().settings.automations, left);
            assert!(store.session(1).is_none());
            assert_eq!(store.session(2), Some(Secret::new("other")));
        }
    }

    #[test]
    fn only_the_known_session_is_renewed() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        let secret = Secret::new;
        store.set_session(1, &secret("one")).unwrap();

        assert!(
            store
                .renew_session(1, &secret("one"), &secret("two"))
                .unwrap()
        );
        assert!(
            !store
                .renew_session(1, &secret("one"), &secret("three"))
                .unwrap()
        );
        assert!(
            !store
                .renew_session(2, &secret("one"), &secret("three"))
                .unwrap()
        );

        assert_eq!(store.session(1), Some(secret("two")));
        assert_eq!(store.session(2), None);
    }

    #[test]
    fn updates_only_with_the_known_session() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path());
        let session = Secret::new("one");
        store.set_session(1, &session).unwrap();
        let add = |user_id| move |saved: &mut Saved| saved.accounts.push(account(user_id));

        assert!(store.update_if_session(1, Some(&session), add(1)).unwrap());
        assert!(store.update_if_session(2, None, add(2)).unwrap());
        assert!(!store.update_if_session(1, None, add(3)).unwrap());
        assert!(!store.update_if_session(2, Some(&session), add(4)).unwrap());

        assert_eq!(store.saved().accounts, [account(1), account(2)]);
    }

    #[test]
    fn secret_debug_is_hidden() {
        assert_eq!(format!("{:?}", Secret::new(COOKIE)), "***");
    }
}
