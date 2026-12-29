//! Lets a Roblox client that starts need less of the computer, with two files that
//! Roblox reads for a moment while it starts: the flags it officially allows and its
//! own settings.
//!
//! All clients share these files. So they only differ for that moment, and get
//! back what they had. What was changed is noted in a file of the launcher
//! first, so that the next launcher can undo it if this one can't.
//!
//! A client also saves the cap it started with whenever somebody uses it. So the
//! person's own is looked after as long as such a client runs.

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
/// Potato graphics: the lowest that the flags of Roblox's official list allow. It
/// ignores those that aren't on the list, see
/// https://devforum.roblox.com/t/allowlist-for-local-client-configuration-via-fast-flags/3966569
const POTATO: [(&str, &str); 13] = [
    ("DFIntDebugFRMQualityLevelOverride", "1"),
    ("DFFlagTextureQualityOverrideEnabled", "True"),
    ("DFIntTextureQualityOverride", "0"),
    // One sample is no anti-aliasing.
    ("FIntDebugForceMSAASamples", "1"),
    // The light stays as it is.
    ("DFFlagDebugPauseVoxelizer", "True"),
    ("FFlagDebugSkyGray", "True"),
    ("FIntFRMMinGrassDistance", "0"),
    ("FIntFRMMaxGrassDistance", "0"),
    ("FIntGrassMovementReducedMotionFactor", "0"),
    // From this distance on models are drawn simpler.
    ("DFIntCSGLevelOfDetailSwitchingDistance", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL12", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL23", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL34", "0"),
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

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Cap {
    /// This is the oldest settings file it is about.
    number: u32,
    /// The person's own.
    before: String,
    /// Those of all clients since. They save theirs whenever somebody uses them.
    now: Vec<String>,
}

/// How the next client starts.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Start {
    pub vulkan: bool,
    /// The lowest graphics there are.
    pub potato: bool,
    /// At most so many frames per second.
    pub fps: Option<u32>,
}

pub struct Light {
    /// Roblox's own folder.
    roblox: PathBuf,
    /// Is there as long as something is changed, or a client could still do it.
    note: PathBuf,
    /// What the files are changed for, as long as clients start that have to find
    /// them like that.
    starts: Mutex<Option<(Option<PathBuf>, Start)>>,
}

impl Light {
    pub fn new(roblox: PathBuf, note: PathBuf) -> Light {
        Light {
            roblox,
            note,
            starts: Mutex::default(),
        }
    }

    /// For the next client that starts. `version` is the folder of its program,
    /// without it there is only the frame limit. What doesn't work out is left as it
    /// is: the client then only needs more. If the files are still changed for the
    /// same, it doesn't touch them: others may be reading them.
    pub fn prepare(&self, version: Option<&Path>, start: Start) {
        let mut starts = self.lock();
        let wanted = (version.map(Path::to_path_buf), start);
        if starts.as_ref() == Some(&wanted) {
            return;
        }
        let Ok(known) = with_retries(|| self.undo()) else {
            return;
        };
        let changes = Changes {
            flags: version
                .filter(|_| start.vulkan || start.potato)
                .and_then(|version| with_flags(version.join(FLAGS), start)),
            cap: start
                .fps
                .and_then(|fps| {
                    let (number, file) = newest_settings(&self.roblox)?;
                    capped(number, &file, fps, known.as_ref())
                })
                .or(known),
        };
        // Never changes what couldn't be undone.
        if self.write_note(&changes).is_err() {
            return;
        }
        *starts = Some(wanted);
        if let Some(flags) = &changes.flags {
            let _ = flags.file.parent().map(fs::create_dir_all);
            let _ = write(&flags.file, flags.now.as_bytes());
        }
        if let Some(fps) = start.fps
            && let Some((_, file)) = newest_settings(&self.roblox)
        {
            let _ = change_cap(&file, |_| Some(fps.to_string()));
        }
    }

    /// Gives the files back what they had. Does nothing if nothing is changed.
    /// False if a file is blocked, even after some tries. Blocks meanwhile.
    pub fn put_back(&self) -> bool {
        let mut starts = self.lock();
        *starts = None;
        with_retries(|| self.undo()).is_ok()
    }

    /// Has to be called again and again while a client with a cap runs: it saves
    /// its cap as the person's own whenever somebody uses it.
    pub fn look_after(&self) {
        if self.lock().is_none() {
            let _ = self.undo();
        }
    }

    /// Whether a client starts that has to find changed files.
    pub fn is_prepared(&self) -> bool {
        self.lock().is_some()
    }

    pub fn is_noted(&self) -> bool {
        self.note.exists()
    }

    /// Call it when no Roblox runs that could still save a cap.
    pub fn forget(&self) {
        let starts = self.lock();
        if starts.is_none() && self.undo().is_ok() {
            let _ = fs::remove_file(&self.note);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<(Option<PathBuf>, Start)>> {
        self.starts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_note(&self, changes: &Changes) -> io::Result<()> {
        write(&self.note, &serde_json::to_vec(changes)?)
    }

    /// Leaves alone what somebody else has changed since. Fails if something is
    /// still to be undone. Gives what a client could still change.
    fn undo(&self) -> io::Result<Option<Cap>> {
        let note = match fs::read(&self.note) {
            Ok(note) => note,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let Ok(Changes { flags, cap }) = serde_json::from_slice(&note) else {
            // Nobody can tell what it said, but a person may want to look.
            fs::rename(&self.note, self.note.with_extension("bad"))?;
            return Ok(None);
        };
        // The second one is also tried if the first one fails.
        let flags_undone = flags.as_ref().map_or(Ok(()), Flags::undo);
        let known = cap.clone().map(|cap| self.undo_cap(cap)).transpose()?;
        flags_undone?;
        if known.is_none() {
            fs::remove_file(&self.note)?;
        } else if flags.is_some() || known != cap {
            self.write_note(&Changes {
                flags: None,
                cap: known.clone(),
            })?;
        }
        Ok(known)
    }

    fn undo_cap(&self, mut cap: Cap) -> io::Result<Cap> {
        // Roblox may have gone on with a new file, and taken a cap along.
        let mut files = settings_files(&self.roblox);
        files.retain(|&(number, _)| number >= cap.number);
        files.sort();
        for (_, file) in files {
            let mut own = None;
            change_cap(&file, |now| {
                if cap.now.iter().any(|cap| cap == now) {
                    return Some(cap.before.clone());
                }
                own = Some(now.to_string());
                None
            })?;
            // The person has chosen another one meanwhile.
            cap.before = own.unwrap_or(cap.before);
        }
        Ok(cap)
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

/// The person's own flags, and those for this start. None if they can't be read.
fn with_flags(file: PathBuf, start: Start) -> Option<Flags> {
    let before = match fs::read_to_string(&file) {
        Ok(before) => Some(before),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    let mut flags: Map<String, Value> = match &before {
        Some(before) => serde_json::from_str(before).ok()?,
        None => Map::new(),
    };
    if start.vulkan {
        for other in OTHERS {
            flags.remove(other);
        }
        flags.insert(VULKAN.into(), "True".into());
    }
    if start.potato {
        flags.extend(POTATO.map(|(name, value)| (name.into(), value.into())));
    }
    let now = serde_json::to_string(&flags).ok()?;
    Some(Flags { file, before, now })
}

/// Roblox counts them up when it changes what is in them.
fn newest_settings(roblox: &Path) -> Option<(u32, PathBuf)> {
    settings_files(roblox).into_iter().max()
}

/// The player's settings files, each with its number.
fn settings_files(roblox: &Path) -> Vec<(u32, PathBuf)> {
    let files = fs::read_dir(roblox).into_iter().flatten().flatten();
    let numbered = files.filter_map(|file| {
        let name = file.file_name().into_string().ok()?;
        let number = name.strip_prefix("GlobalBasicSettings_")?;
        let number = number.strip_suffix(".xml")?.parse().ok()?;
        Some((number, file.path()))
    });
    numbered.collect()
}

/// None if the file has no cap.
fn capped(number: u32, file: &Path, fps: u32, known: Option<&Cap>) -> Option<Cap> {
    let settings = fs::read_to_string(file).ok()?;
    let before = cap_in(&settings)?.1.to_string();
    let mut now = known.map_or(Vec::new(), |known| known.now.clone());
    let fps = fps.to_string();
    if !now.contains(&fps) {
        now.push(fps);
    }
    Some(Cap {
        number: known.map_or(number, |known| known.number.min(number)),
        before,
        now,
    })
}

/// The frame limit, with what is in front of it and behind it.
fn cap_in(settings: &str) -> Option<(&str, &str, &str)> {
    let at = settings.find(FPS_CAP.0)? + FPS_CAP.0.len();
    let (front, rest) = settings.split_at(at);
    let (cap, behind) = rest.split_at(rest.find(FPS_CAP.1)?);
    Some((front, cap, behind))
}

/// Gives the frame limit what `change` makes of it, and changes nothing else.
fn change_cap(file: &Path, change: impl FnOnce(&str) -> Option<String>) -> io::Result<()> {
    let settings = match fs::read_to_string(file) {
        Ok(settings) => settings,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let Some((front, now, behind)) = cap_in(&settings) else {
        return Ok(());
    };
    match change(now) {
        Some(new) if new != now => write(file, format!("{front}{new}{behind}").as_bytes()),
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
    #[cfg(windows)]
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
            self.start(Start {
                vulkan: true,
                potato: false,
                fps: Some(fps),
            });
        }

        fn start(&self, start: Start) {
            self.light.prepare(Some(&self.path("version-1")), start);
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

        /// Nothing is left of any change, and nothing is once Roblox is closed.
        fn is_as_before(&self) -> bool {
            let is_undone =
                self.settings() == SETTINGS && !self.path("version-1/ClientSettings").exists();
            Test::launcher(&self.dir).forget();
            is_undone && self.settings() == SETTINGS && !self.light.is_noted()
        }

        fn save(&self, cap: &str) {
            let saved = SETTINGS.replace("240", cap);
            fs::write(self.path("GlobalBasicSettings_13.xml"), saved).unwrap();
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
    fn the_next_one_that_starts_the_same_way_finds_them_untouched() {
        let test = Test::new();
        test.prepare(15);
        // Roblox reads it just now, so it could not be written.
        let file = test.path("GlobalBasicSettings_13.xml");
        let written = || fs::metadata(&file).unwrap().modified().unwrap();
        let before = written();
        thread::sleep(Duration::from_millis(20));

        test.prepare(15);
        assert_eq!(written(), before);
        test.prepare(30);
        assert_eq!(test.settings(), SETTINGS.replace("240", "30"));

        assert!(test.light.put_back());
        assert!(test.is_as_before());
    }

    #[test]
    fn potato_graphics_come_alone_or_with_the_rest() {
        let test = Test::new();
        fs::create_dir(test.path("version-1/ClientSettings")).unwrap();
        let own = r#"{"FFlagDebugSkyGray":"False","FFlagDebugGraphicsPreferD3D11":"True"}"#;
        fs::write(test.flags_file(), own).unwrap();
        let mut expected: Map<String, Value> = serde_json::from_str(own).unwrap();
        expected.extend(POTATO.map(|(name, value)| (name.into(), value.into())));

        // A shown one draws as the person wants, without a frame limit.
        test.start(Start {
            potato: true,
            ..Start::default()
        });
        assert!(test.light.is_prepared());
        assert_eq!(test.flags(), Value::Object(expected.clone()));
        assert_eq!(test.settings(), SETTINGS);
        assert!(test.light.put_back());
        assert!(!test.light.is_prepared() && !test.light.is_noted());
        assert_eq!(fs::read_to_string(test.flags_file()).unwrap(), own);

        test.start(Start {
            vulkan: true,
            potato: true,
            fps: Some(15),
        });
        expected.remove("FFlagDebugGraphicsPreferD3D11");
        expected.insert(VULKAN.into(), "True".into());
        assert_eq!(test.flags(), Value::Object(expected));
        assert_eq!(test.settings(), SETTINGS.replace("240", "15"));
        // The launcher crashed meanwhile.
        Test::launcher(&test.dir).put_back();
        assert_eq!(fs::read_to_string(test.flags_file()).unwrap(), own);
        assert_eq!(test.settings(), SETTINGS);
    }

    /// A shown one starts while a hidden one with a cap still runs.
    #[test]
    fn potato_graphics_alone_keep_looking_after_a_cap() {
        let test = Test::new();
        test.prepare(15);
        test.light.put_back();
        test.start(Start {
            potato: true,
            ..Start::default()
        });
        assert_eq!(test.settings(), SETTINGS);
        test.light.put_back();
        test.save("15");
        test.light.look_after();
        assert_eq!(test.settings(), SETTINGS);
    }

    #[test]
    fn a_client_that_saves_its_cap_doesnt_change_the_persons_own() {
        let test = Test::new();
        for fps in [15, 60] {
            test.prepare(fps);
            // Another client starts right now and has to find it.
            test.light.look_after();
            assert_eq!(test.settings(), SETTINGS.replace("240", &fps.to_string()));
            assert!(test.light.put_back());
        }
        for cap in ["15", "60", "15"] {
            test.save(cap);
            test.light.look_after();
            assert_eq!(test.settings(), SETTINGS);
        }

        // The person chooses another one.
        test.save("120");
        test.light.look_after();
        test.save("15");
        // The launcher was closed meanwhile.
        Test::launcher(&test.dir).put_back();
        assert_eq!(test.settings(), SETTINGS.replace("240", "120"));

        test.light.forget();
        test.save("15");
        test.light.look_after();
        assert_eq!(test.settings(), SETTINGS.replace("240", "15"));
    }

    #[test]
    fn a_cap_that_is_the_persons_own_stays() {
        let test = Test::new();
        test.save("15");
        test.prepare(15);
        test.light.put_back();
        test.light.look_after();
        assert_eq!(test.settings(), SETTINGS.replace("240", "15"));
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

    // Only there a program can keep others from a file.
    #[cfg(windows)]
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

    // Only there a program can keep others from a file.
    #[cfg(windows)]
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
        let start = Start {
            vulkan: true,
            potato: true,
            fps: Some(30),
        };
        test.light.prepare(None, start);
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
        assert!(test.light.put_back());
        test.light.forget();
        assert!(!test.path("note").exists());
        assert!(!test.path("version-1").exists());
    }
}
