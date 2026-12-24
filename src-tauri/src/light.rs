//! Lets a Roblox client that starts hidden need less of the computer, with two
//! files that Roblox reads for a moment while it starts: the flags it officially
//! allows and its own settings.
//!
//! All clients share these files. So they only differ for that moment, and get
//! back what they had. What was changed is noted in a file of the launcher
//! first, so that the next launcher can undo it if this one can't.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::{fs, io};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::storage::with_retries;

const FLAGS: &str = "ClientSettings/ClientAppSettings.json";
/// It reserves about a third less memory with this one.
const VULKAN: &str = "FFlagDebugGraphicsPreferVulkan";
/// They could win over it.
const OTHERS: [&str; 2] = [
    "FFlagDebugGraphicsPreferD3D11",
    "FFlagDebugGraphicsPreferOpenGL",
];
const FPS_CAP: (&str, &str) = (r#"<int name="FramerateCap">"#, "</int>");

/// What was changed in Roblox's files, to undo it.
#[derive(Default, Serialize, Deserialize)]
struct Changes {
    flags: Option<Flags>,
    cap: Option<Cap>,
}

#[derive(Serialize, Deserialize)]
struct Flags {
    file: PathBuf,
    /// None if there was no such file.
    before: Option<String>,
    now: String,
}

#[derive(Serialize, Deserialize)]
struct Cap {
    file: PathBuf,
    before: String,
    now: String,
}

pub struct Light {
    /// Roblox's own folder.
    roblox: PathBuf,
    /// Is there as long as something is changed.
    note: PathBuf,
    one_at_a_time: Mutex<()>,
}

impl Light {
    pub fn new(roblox: PathBuf, note: PathBuf) -> Light {
        Light {
            roblox,
            note,
            one_at_a_time: Mutex::default(),
        }
    }

    /// The next client that starts gets at most so many frames per second. It also
    /// draws with Vulkan if `version` is given, the folder of its program. What
    /// doesn't work out is left as it is: the client then only needs more.
    pub fn prepare(&self, version: Option<&Path>, fps: u32) {
        let _one = self.lock();
        if !self.undo() {
            return;
        }
        let changes = Changes {
            flags: version.and_then(|version| with_vulkan(version.join(FLAGS))),
            cap: newest_settings(&self.roblox).and_then(|(_, file)| capped(file, fps)),
        };
        // Never changes what couldn't be undone.
        let noted = serde_json::to_vec(&changes).map(|note| write(&self.note, &note));
        if !matches!(noted, Ok(Ok(()))) {
            let _ = fs::remove_file(&self.note);
            return;
        }
        if let Some(flags) = &changes.flags {
            let _ = flags.file.parent().map(fs::create_dir_all);
            let _ = write(&flags.file, flags.now.as_bytes());
        }
        if let Some(cap) = &changes.cap {
            let _ = replace_cap(&cap.file, &cap.before, &cap.now);
        }
    }

    /// Gives the files back what they had. Does nothing if nothing is changed.
    /// False if a file is blocked, even after some tries. Blocks meanwhile.
    pub fn put_back(&self) -> bool {
        let _one = self.lock();
        self.undo()
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        let lock = self.one_at_a_time.lock();
        lock.unwrap_or_else(PoisonError::into_inner)
    }

    /// Leaves alone what somebody else has changed since. False if something is
    /// still to be undone.
    fn undo(&self) -> bool {
        let note = match fs::read(&self.note) {
            Ok(note) => note,
            Err(error) => return error.kind() == io::ErrorKind::NotFound,
        };
        let Ok(changes) = serde_json::from_slice::<Changes>(&note) else {
            // Nobody can tell what it said, but a person may want to look.
            return fs::rename(&self.note, self.note.with_extension("bad")).is_ok();
        };
        let mut done = true;
        if let Some(flags) = changes.flags {
            done &= with_retries(|| flags.undo()).is_ok();
        }
        if let Some(cap) = changes.cap {
            done &= with_retries(|| replace_cap(&cap.file, &cap.now, &cap.before)).is_ok();
            // Roblox may have gone on with a new file, and taken the cap along.
            if let Some((number, newer)) = newest_settings(&self.roblox)
                && number_of(&cap.file).is_some_and(|old| old < number)
            {
                done &= with_retries(|| replace_cap(&newer, &cap.now, &cap.before)).is_ok();
            }
        }
        if done {
            let _ = fs::remove_file(&self.note);
        }
        done
    }
}

impl Flags {
    fn undo(&self) -> io::Result<()> {
        match fs::read_to_string(&self.file) {
            Ok(now) if now == self.now => {}
            // An update of Roblox removes it with its folder.
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => return Ok(()),
        }
        if let Some(before) = &self.before {
            return write(&self.file, before.as_bytes());
        }
        fs::remove_file(&self.file)?;
        // Fails if there is anything else in it.
        let _ = self.file.parent().map(fs::remove_dir);
        Ok(())
    }
}

/// The person's own flags, and Vulkan. None if they can't be read.
fn with_vulkan(file: PathBuf) -> Option<Flags> {
    let before = match fs::read_to_string(&file) {
        Ok(before) => Some(before),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    let mut flags: Map<String, Value> = match &before {
        Some(before) => serde_json::from_str(before).ok()?,
        None => Map::new(),
    };
    for other in OTHERS {
        flags.remove(other);
    }
    flags.insert(VULKAN.into(), "True".into());
    let now = serde_json::to_string(&flags).ok()?;
    Some(Flags { file, before, now })
}

/// Roblox counts them up when it changes what is in them.
fn newest_settings(roblox: &Path) -> Option<(u32, PathBuf)> {
    let files = fs::read_dir(roblox).ok()?.flatten();
    let numbered = files.filter_map(|file| Some((number_of(&file.path())?, file.path())));
    numbered.max()
}

/// None if it isn't one of the player's settings files.
fn number_of(file: &Path) -> Option<u32> {
    let number = file.file_name()?.to_str()?;
    let number = number.strip_prefix("GlobalBasicSettings_")?;
    number.strip_suffix(".xml")?.parse().ok()
}

/// None if there is nothing to change.
fn capped(file: PathBuf, fps: u32) -> Option<Cap> {
    let settings = fs::read_to_string(&file).ok()?;
    let before = cap_in(&settings)?.1.to_string();
    let now = fps.to_string();
    (before != now).then_some(Cap { file, before, now })
}

/// The frame limit, with what is in front of it and behind it.
fn cap_in(settings: &str) -> Option<(&str, &str, &str)> {
    let at = settings.find(FPS_CAP.0)? + FPS_CAP.0.len();
    let (front, rest) = settings.split_at(at);
    let (cap, behind) = rest.split_at(rest.find(FPS_CAP.1)?);
    Some((front, cap, behind))
}

/// Changes nothing else in the file, and nothing at all if it isn't `from` anymore.
/// Fails if it still is because the file can't be read or written.
fn replace_cap(file: &Path, from: &str, to: &str) -> io::Result<()> {
    let settings = match fs::read_to_string(file) {
        Ok(settings) => settings,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    match cap_in(&settings) {
        Some((front, cap, behind)) if cap == from => {
            write(file, format!("{front}{to}{behind}").as_bytes())
        }
        _ => Ok(()),
    }
}

/// The file has either its old content or all of the new one, also if the power
/// fails.
fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(bytes)?;
    new.as_file().sync_all()?;
    new.persist(file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use std::thread;
    use std::time::Duration;
    use tempfile::{TempDir, tempdir};

    const SETTINGS: &str = "<roblox>\r\n\t<bool name=\"A\">true</bool>\r\n\t<int name=\"FramerateCap\">240</int>\r\n\t<int name=\"B\">15</int>\r\n</roblox>";

    struct Test {
        dir: TempDir,
        light: Light,
    }

    impl Test {
        fn new() -> Test {
            let dir = tempdir().unwrap();
            fs::create_dir_all(dir.path().join("version-1")).unwrap();
            fs::write(dir.path().join("GlobalBasicSettings_13.xml"), SETTINGS).unwrap();
            let light = Test::launcher(&dir);
            Test { dir, light }
        }

        fn launcher(dir: &TempDir) -> Light {
            Light::new(dir.path().into(), dir.path().join("note"))
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn prepare(&self, fps: u32) {
            self.light.prepare(Some(&self.path("version-1")), fps);
        }

        fn settings(&self) -> String {
            fs::read_to_string(self.path("GlobalBasicSettings_13.xml")).unwrap()
        }

        fn flags_file(&self) -> PathBuf {
            self.path("version-1").join(FLAGS)
        }

        fn flags(&self) -> Value {
            serde_json::from_slice(&fs::read(self.flags_file()).unwrap()).unwrap()
        }

        /// Nothing is left of any change.
        fn is_as_before(&self) -> bool {
            self.settings() == SETTINGS
                && !self.path("version-1/ClientSettings").exists()
                && !self.path("note").exists()
        }
    }

    #[test]
    fn a_client_gets_vulkan_and_a_frame_limit_until_it_has_read_them() {
        let test = Test::new();

        test.prepare(15);

        assert_eq!(test.settings(), SETTINGS.replace("240", "15"));
        assert_eq!(test.flags(), serde_json::json!({ VULKAN: "True" }));

        test.light.put_back();

        assert!(test.is_as_before());
        test.light.put_back();
        assert!(test.is_as_before());
    }

    #[test]
    fn two_in_a_row_still_lead_back_to_the_beginning() {
        let test = Test::new();
        test.prepare(15);
        test.prepare(60);
        assert_eq!(test.settings(), SETTINGS.replace("240", "60"));

        test.light.put_back();

        assert!(test.is_as_before());
    }

    #[test]
    fn what_cant_be_undone_yet_is_not_forgotten() {
        let test = Test::new();
        test.prepare(15);
        let file = test.path("GlobalBasicSettings_13.xml");
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        assert!(!test.light.put_back());
        test.prepare(30);
        drop(locked);
        assert_eq!(test.settings(), SETTINGS.replace("240", "15"));

        test.light.put_back();

        assert!(test.is_as_before());
    }

    #[test]
    fn a_file_that_is_blocked_for_a_moment_is_put_back_all_the_same() {
        let test = Test::new();
        test.prepare(15);
        let file = test.path("GlobalBasicSettings_13.xml");
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        let unlock = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            drop(locked);
        });

        assert!(test.light.put_back());

        assert!(test.is_as_before());
        unlock.join().unwrap();
    }

    #[test]
    fn a_damaged_note_is_kept() {
        let test = Test::new();
        fs::write(test.path("note"), [0; 20]).unwrap();
        assert!(test.light.put_back());
        assert_eq!(fs::read(test.path("note.bad")).unwrap(), [0; 20]);
        assert!(!test.path("note").exists());
    }

    #[test]
    fn a_new_settings_file_of_roblox_doesnt_keep_the_cap() {
        let test = Test::new();
        test.prepare(15);
        let newer = test.path("GlobalBasicSettings_14.xml");
        fs::write(&newer, test.settings()).unwrap();

        test.light.put_back();

        assert!(test.is_as_before());
        assert_eq!(fs::read_to_string(newer).unwrap(), SETTINGS);
    }

    #[test]
    fn the_next_launcher_undoes_what_a_crash_left() {
        let test = Test::new();
        test.prepare(15);

        Test::launcher(&test.dir).put_back();

        assert!(test.is_as_before());
    }

    #[test]
    fn the_persons_own_flags_stay() {
        let test = Test::new();
        let own = r#"{ "FFlagDebugGraphicsPreferD3D11": "True",  "FFlagHandleAltEnterFullscreenManually": "False" }"#;
        fs::create_dir(test.path("version-1/ClientSettings")).unwrap();
        fs::write(test.flags_file(), own).unwrap();

        test.prepare(15);

        let expected =
            serde_json::json!({ "FFlagHandleAltEnterFullscreenManually": "False", VULKAN: "True" });
        assert_eq!(test.flags(), expected);
        test.light.put_back();
        assert_eq!(fs::read_to_string(test.flags_file()).unwrap(), own);
    }

    #[test]
    fn flags_that_cant_be_read_are_left_alone() {
        let test = Test::new();
        fs::create_dir(test.path("version-1/ClientSettings")).unwrap();
        fs::write(test.flags_file(), "{ broken").unwrap();

        test.prepare(15);

        assert_eq!(fs::read_to_string(test.flags_file()).unwrap(), "{ broken");
        assert_eq!(test.settings(), SETTINGS.replace("240", "15"));
    }

    #[test]
    fn what_was_changed_meanwhile_stays() {
        let test = Test::new();
        test.prepare(15);
        // The person changed one setting in Roblox, then another.
        let changed = test.settings().replace("true", "false");
        fs::write(test.path("GlobalBasicSettings_13.xml"), &changed).unwrap();

        test.light.put_back();

        assert_eq!(test.settings(), SETTINGS.replace("true", "false"));

        test.prepare(15);
        let changed = test
            .settings()
            .replace(">15</int>\r\n\t<int", ">120</int>\r\n\t<int");
        fs::write(test.path("GlobalBasicSettings_13.xml"), &changed).unwrap();
        fs::write(test.flags_file(), "{}").unwrap();
        test.light.put_back();
        assert_eq!(test.settings(), changed);
        assert_eq!(fs::read_to_string(test.flags_file()).unwrap(), "{}");
    }

    #[test]
    fn without_a_version_only_the_frames_are_limited() {
        let test = Test::new();
        test.light.prepare(None, 30);
        assert_eq!(test.settings(), SETTINGS.replace("240", "30"));
        assert!(!test.flags_file().exists());
        test.light.put_back();
        assert!(test.is_as_before());
    }

    #[test]
    fn only_the_newest_settings_of_the_player_count() {
        let test = Test::new();
        for name in [
            "GlobalBasicSettings_9.xml",
            "GlobalBasicSettings_13_Studio.xml",
        ] {
            fs::write(test.path(name), SETTINGS).unwrap();
        }

        test.prepare(15);

        assert_eq!(test.settings(), SETTINGS.replace("240", "15"));
        for name in [
            "GlobalBasicSettings_9.xml",
            "GlobalBasicSettings_13_Studio.xml",
        ] {
            assert_eq!(fs::read_to_string(test.path(name)).unwrap(), SETTINGS);
        }
    }

    #[test]
    fn a_roblox_without_such_files_is_no_problem() {
        let test = Test::new();
        fs::remove_file(test.path("GlobalBasicSettings_13.xml")).unwrap();
        // An update of Roblox takes the old version away while it is changed.
        test.prepare(15);
        fs::remove_dir_all(test.path("version-1")).unwrap();
        test.light.put_back();
        assert!(!test.path("note").exists());
        assert!(!test.path("version-1").exists());
    }
}
