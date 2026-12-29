//! Lets a Roblox client that starts need less of the computer, with two files that
//! Roblox reads for a moment while it starts: the flags it officially allows and its
//! own settings.
//!
//! All clients share these files. So they only differ for that moment, and get
//! back what they had. What was changed is noted in a file of the launcher
//! first, so that the next launcher can undo it if this one can't.
//!
//! A client also saves the cap, the volume and the window it started with whenever
//! somebody uses it. So the person's own are looked after as long as such a client runs.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::{fs, io, iter};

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
pub(crate) const POTATO: [(&str, &str); 13] = [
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

/// A setting in Roblox's own file: what is in front of its value and behind it.
type Setting = (&'static str, &'static str);
const FPS_CAP: Setting = (r#"<int name="FramerateCap">"#, "</int>");
/// All that a client plays. No flag of Roblox's official list is about sound.
const VOLUMES: [Setting; 3] = [
    (r#"<float name="MasterVolume">"#, "</float>"),
    (r#"<float name="VoiceChatVolume">"#, "</float>"),
    (r#"<float name="PartyVoiceVolume">"#, "</float>"),
];
const SILENT: &str = "0";
const SIZE: Setting = (r#"<Vector2 name="StartScreenSize">"#, "</Vector2>");
/// The window a client opens. The smaller it is, the less memory its pictures need. The
/// size is first, because it tells whose window it is.
const WINDOW: [Setting; 3] = [
    SIZE,
    (r#"<bool name="StartMaximized">"#, "</bool>"),
    (r#"<bool name="Fullscreen">"#, "</bool>"),
];
/// Roblox's window can't be smaller on a Mac. Written as Roblox does it.
const SMALLEST: &str = "\n\t\t\t\t<X>800</X>\n\t\t\t\t<Y>600</Y>\n\t\t\t";
/// With its edges a client saves a little more than it got.
const STILL_SMALL: (f64, f64) = (900., 700.);

/// What was changed in Roblox's files, to undo it.
#[derive(Default, Serialize, Deserialize)]
struct Changes {
    flags: Option<Flags>,
    #[serde(flatten)]
    own: Own,
}

/// What the person has in Roblox's own settings, as far as it was changed.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Own {
    cap: Option<Kept>,
    /// As in `VOLUMES`. A note of an earlier version has none.
    #[serde(default)]
    volumes: [Option<Kept>; VOLUMES.len()],
    /// As in `WINDOW`.
    #[serde(default)]
    window: [Option<Kept>; WINDOW.len()],
}

impl Own {
    fn has(&self, setting: Setting) -> bool {
        let mut each = self.clone();
        each.each()
            .any(|(one, kept)| one == setting && kept.is_some())
    }

    fn each(&mut self) -> impl Iterator<Item = (Setting, &mut Option<Kept>)> {
        let volumes = VOLUMES.into_iter().zip(&mut self.volumes);
        let window = WINDOW.into_iter().zip(&mut self.window);
        iter::once((FPS_CAP, &mut self.cap))
            .chain(volumes)
            .chain(window)
    }
}

#[derive(Serialize, Deserialize)]
struct Flags {
    file: PathBuf,
    /// None if there was no such file.
    before: Option<String>,
    now: String,
}

/// One setting of the person.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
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
    /// Without any sound.
    pub muted: bool,
    /// With all that makes a client need less memory on a Mac, see `processes` there.
    /// Here it is a small window.
    pub save_ram: bool,
}

impl Start {
    /// Whether it needs anything in one of the files.
    pub fn changes_files(&self) -> bool {
        *self != Start::default()
    }

    /// What a setting has to be. None if it is up to the person.
    fn value_of(&self, setting: Setting) -> Option<String> {
        if setting == FPS_CAP {
            return self.fps.map(|fps| fps.to_string());
        }
        if VOLUMES.contains(&setting) {
            return self.muted.then(|| SILENT.to_owned());
        }
        let value = if setting == SIZE { SMALLEST } else { "false" };
        self.save_ram.then(|| value.to_owned())
    }
}

/// Whether the system didn't let the launcher write the flags the last time.
static REFUSED: AtomicBool = AtomicBool::new(false);

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn flags_are_refused() -> bool {
    REFUSED.load(Ordering::Relaxed)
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
    /// without it there are only those in Roblox's own settings. What doesn't work out
    /// is left as it is: the client then only needs more. If the files are still changed
    /// for the same, it doesn't touch them: others may be reading them.
    pub fn prepare(&self, version: Option<&Path>, start: Start) {
        let mut starts = self.lock();
        let wanted = (version.map(Path::to_path_buf), start);
        if starts.as_ref() == Some(&wanted) {
            return;
        }
        let Ok(known) = with_retries(|| self.undo()) else {
            return;
        };
        let (mut own, stuck) = known.unwrap_or_default();
        let settings = newest_settings(&self.roblox);
        if let Some((number, file)) = &settings {
            // Roblox could just be writing it.
            let text = with_retries(|| fs::read_to_string(file)).unwrap_or_default();
            for (setting, kept) in own.each() {
                if let Some(value) = start.value_of(setting)
                    && let Some((_, before, _)) = value_in(&text, setting)
                {
                    *kept = Some(Kept::with(kept.take(), *number, before, value));
                }
            }
        }
        // Those that nobody lets it take away stay noted with what was there before.
        let is_stuck = stuck.is_some();
        let new = version.filter(|_| !is_stuck && (start.vulkan || start.potato));
        let new = new.and_then(|version| with_flags(version.join(FLAGS), start));
        let changes = Changes {
            flags: stuck.or(new),
            own,
        };
        // Never changes what couldn't be undone.
        if self.write_note(&changes).is_err() {
            return;
        }
        *starts = Some(wanted);
        if let Some(flags) = changes.flags.as_ref().filter(|_| !is_stuck) {
            REFUSED.store(flags.write() == Err(Refused), Ordering::Relaxed);
        }
        if let Some((_, file)) = settings {
            let _ = change(&file, |setting, _| {
                start.value_of(setting).filter(|_| changes.own.has(setting))
            });
        }
    }

    /// For a client that shares its files with nobody: they stay as they are until its
    /// next start. First they get back what they had, and what the person chooses from
    /// then on counts. Flags are up to what Roblox runs in.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn for_one(&self, start: Start) {
        let start = Start {
            vulkan: false,
            potato: false,
            ..start
        };
        self.put_back();
        // The last client is gone.
        self.forget();
        if start.changes_files() {
            self.prepare(None, start);
        }
    }

    /// Gives the files back what they had. Does nothing if nothing is changed.
    /// False if a file is blocked, even after some tries. Blocks meanwhile.
    pub fn put_back(&self) -> bool {
        let mut starts = self.lock();
        *starts = None;
        with_retries(|| self.undo()).is_ok()
    }

    /// Has to be called again and again while a client runs that started with
    /// any of its settings changed: it saves that as the person's own whenever somebody uses it.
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

    /// Call it when no Roblox runs that could still save what it started with.
    pub fn forget(&self) {
        let starts = self.lock();
        let is_undone = |left: Option<Left>| left.is_none_or(|(_, stuck)| stuck.is_none());
        if starts.is_none() && self.undo().is_ok_and(is_undone) {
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
    /// still to be undone. Gives what is left.
    fn undo(&self) -> io::Result<Option<Left>> {
        let note = match fs::read(&self.note) {
            Ok(note) => note,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let Ok(Changes { flags, own }) = serde_json::from_slice(&note) else {
            // Nobody can tell what it said, but a person may want to look.
            fs::rename(&self.note, self.note.with_extension("bad"))?;
            return Ok(None);
        };
        // The second one is also tried if the first one fails.
        let flags_undone = flags.as_ref().map_or(Ok(()), Flags::undo);
        let known = self.undo_settings(own.clone())?;
        let had_flags = flags.is_some();
        // Waiting doesn't help if the system refuses it. The rest goes on without.
        let stuck = match flags_undone {
            Err(error) if is_refused(&error) => {
                REFUSED.store(true, Ordering::Relaxed);
                flags
            }
            undone => undone.map(|()| None)?,
        };
        if known == Own::default() && stuck.is_none() {
            fs::remove_file(&self.note)?;
            return Ok(None);
        }
        if had_flags && stuck.is_none() || known != own {
            let changes = Changes {
                flags: stuck,
                own: known,
            };
            self.write_note(&changes)?;
            return Ok(Some((changes.own, changes.flags)));
        }
        Ok(Some((known, stuck)))
    }

    fn undo_settings(&self, mut own: Own) -> io::Result<Own> {
        // Roblox may have gone on with a new file, and taken everything along.
        let mut files = settings_files(&self.roblox);
        files.sort();
        for (number, file) in files {
            // Only what is in it once it could be written.
            let mut found = own.clone();
            // Both kinds of clients save that they aren't maximized. Only one is small.
            let mut is_small_one = None;
            change(&file, |setting, now| {
                let mut each = found.each();
                let (_, kept) = each.find(|(known, _)| *known == setting)?;
                let kept = kept.as_mut().filter(|kept| number >= kept.number)?;
                if setting == SIZE {
                    is_small_one = Some(is_small(now));
                }
                let from_window = is_small_one.filter(|_| WINDOW.contains(&setting));
                let is_known = || kept.now.iter().any(|one| one == now);
                if from_window.unwrap_or_else(is_known) {
                    return Some(kept.before.clone());
                }
                // The person has chosen another one meanwhile.
                now.clone_into(&mut kept.before);
                None
            })?;
            own = found;
        }
        Ok(own)
    }
}

impl Kept {
    /// What is known already, with a start that gets `value`.
    fn with(known: Option<Kept>, number: u32, before: &str, value: String) -> Kept {
        let (oldest, mut now) = match known {
            Some(known) => (known.number.min(number), known.now),
            None => (number, Vec::new()),
        };
        if !now.contains(&value) {
            now.push(value);
        }
        Kept {
            number: oldest,
            before: before.to_owned(),
            now,
        }
    }
}

/// What a client could still change, and the flags that the system doesn't let the
/// launcher take away.
type Left = (Own, Option<Flags>);

/// Whether macOS keeps the launcher from changing another app. Ordinary rights of files
/// have another number, and nobody can allow those in the settings.
fn is_refused(error: &io::Error) -> bool {
    const NOT_PERMITTED: i32 = 1;
    // No test can bring about the other one.
    const NO_RIGHTS: i32 = 13;
    let number = if cfg!(test) { NO_RIGHTS } else { NOT_PERMITTED };
    cfg!(unix) && error.raw_os_error() == Some(number)
}

/// The system doesn't let the launcher do it.
#[derive(Debug, PartialEq)]
struct Refused;

impl Flags {
    /// What else doesn't work out doesn't matter.
    fn write(&self) -> Result<(), Refused> {
        let folder = self.file.parent().map_or(Ok(()), fs::create_dir_all);
        let written = folder.and_then(|()| write(&self.file, self.now.as_bytes()));
        match written {
            Err(error) if is_refused(&error) => Err(Refused),
            _ => Ok(()),
        }
    }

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

/// The value of a setting, with what is in front of it and behind it.
fn value_in(settings: &str, (open, close): Setting) -> Option<(&str, &str, &str)> {
    let at = settings.find(open)? + open.len();
    let (front, rest) = settings.split_at(at);
    let (value, behind) = rest.split_at(rest.find(close)?);
    Some((front, value, behind))
}

/// Whether a size could be that of a client that got the smallest one.
fn is_small(size: &str) -> bool {
    let side = |setting| value_in(size, setting)?.1.trim().parse::<f64>().ok();
    let sides = side(("<X>", "</X>")).zip(side(("<Y>", "</Y>")));
    sides.is_some_and(|(x, y)| x <= STILL_SMALL.0 && y <= STILL_SMALL.1)
}

/// Gives all settings that a start can change what `new` makes of them, all at once, and
/// changes nothing else.
fn change(file: &Path, mut new: impl FnMut(Setting, &str) -> Option<String>) -> io::Result<()> {
    let before = match fs::read_to_string(file) {
        Ok(settings) => settings,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut settings = before.clone();
    for setting in iter::once(FPS_CAP).chain(VOLUMES).chain(WINDOW) {
        if let Some((front, now, behind)) = value_in(&settings, setting)
            && let Some(value) = new(setting, now)
        {
            settings = format!("{front}{value}{behind}");
        }
    }
    match settings == before {
        true => Ok(()),
        false => write(file, settings.as_bytes()),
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
                ..Start::default()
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
            self.write(&SETTINGS.replace("240", cap));
        }

        fn write(&self, settings: &str) {
            fs::write(self.path("GlobalBasicSettings_13.xml"), settings).unwrap();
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
            ..Start::default()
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

    /// The settings of `Test`, with a volume of everything and one of voice chat.
    fn loud(all: &str, voice: &str) -> String {
        let volumes = format!(
            "\t<float name=\"MasterVolume\">{all}</float>\r\n\
             \t<float name=\"MasterVolumeStudio\">1</float>\r\n\
             \t<float name=\"VoiceChatVolume\">{voice}</float>\r\n</roblox>"
        );
        SETTINGS.replace("</roblox>", &volumes)
    }

    const MUTED: Start = Start {
        vulkan: false,
        potato: false,
        fps: None,
        muted: true,
        save_ram: false,
    };

    /// The settings of `Test`, with a window.
    fn sized(x: &str, y: &str, is_maximized: bool) -> String {
        let window = format!(
            "\t<bool name=\"Fullscreen\">false</bool>\n\
             \t<bool name=\"StartMaximized\">{is_maximized}</bool>\n\
             \t<Vector2 name=\"StartScreenPosition\">\n\t\t\t\t<X>7</X>\n\t\t\t\t<Y>8</Y>\n\t\t\t</Vector2>\n\
             \t<Vector2 name=\"StartScreenSize\">\n\t\t\t\t<X>{x}</X>\n\t\t\t\t<Y>{y}</Y>\n\t\t\t</Vector2>\n</roblox>"
        );
        SETTINGS.replace("</roblox>", &window)
    }

    #[test]
    fn one_that_saves_ram_opens_small_and_the_person_gets_their_window_back() {
        let test = Test::new();
        let own = sized("1920", "1080", true);
        test.write(&own);
        let start = Start {
            save_ram: true,
            ..Start::default()
        };
        test.start(start);
        assert_eq!(test.settings(), sized("800", "600", false));
        assert!(!test.flags_file().exists());
        assert!(test.light.put_back());
        assert_eq!(test.settings(), own);

        // Somebody uses it, and it saves its window with the edges.
        test.write(&sized("816.5", "638", false));
        test.light.look_after();
        assert_eq!(test.settings(), own);

        // The person makes the window of a shown one smaller.
        let chosen = sized("1280", "720", true);
        test.write(&chosen);
        test.light.look_after();
        assert_eq!(test.settings(), chosen);
        test.start(start);
        test.write(&sized("800", "628", false));
        // The launcher was closed meanwhile.
        Test::launcher(&test.dir).put_back();
        assert_eq!(test.settings(), chosen);
    }

    #[test]
    fn a_person_can_leave_full_screen_while_one_that_saves_ram_runs() {
        let test = Test::new();
        let own = sized("1920", "1080", true);
        test.write(&own);
        test.start(Start {
            save_ram: true,
            ..Start::default()
        });
        assert!(test.light.put_back());

        let full = |settings: String| {
            let off = r#"<bool name="Fullscreen">false"#;
            settings.replace(off, r#"<bool name="Fullscreen">true"#)
        };
        let smaller = sized("1280", "720", false);
        for chosen in [full(own.clone()), own, smaller.clone()] {
            test.write(&chosen);
            test.light.look_after();
            assert_eq!(test.settings(), chosen);
        }
        // The hidden one was shown, and somebody made it full screen for a moment.
        test.write(&full(sized("800", "600", false)));
        test.light.look_after();
        assert_eq!(test.settings(), smaller);
        test.light.forget();
        assert_eq!(test.settings(), smaller);
    }

    #[test]
    fn settings_without_a_window_stay_as_they_are() {
        let test = Test::new();
        test.start(Start {
            save_ram: true,
            ..Start::default()
        });
        assert_eq!(test.settings(), SETTINGS);
        assert!(test.light.put_back());
        assert!(test.is_as_before());
    }

    #[test]
    fn a_muted_one_finds_no_volume_and_the_person_gets_theirs_back() {
        let test = Test::new();
        let own = loud("0.800000012", "1");
        test.write(&own);
        test.start(MUTED);
        assert!(test.light.is_prepared());
        assert_eq!(test.settings(), loud("0", "0"));
        assert!(!test.flags_file().exists());
        assert!(test.light.put_back());
        assert_eq!(test.settings(), own);

        // Somebody uses it, and it saves what it started with.
        test.write(&loud("0", "0"));
        test.light.look_after();
        assert_eq!(test.settings(), own);
        // A person makes it louder in Roblox itself.
        test.write(&loud("0.5", "0"));
        test.light.look_after();
        assert_eq!(test.settings(), loud("0.5", "1"));

        // One with sound and a cap is next. The muted one still runs.
        test.prepare(15);
        assert_eq!(test.settings(), loud("0.5", "1").replace("240", "15"));
        test.light.put_back();
        test.write(&loud("0", "0").replace("240", "15"));
        Test::launcher(&test.dir).put_back();
        assert_eq!(test.settings(), loud("0.5", "1"));
        test.light.forget();
        assert!(!test.light.is_noted());
    }

    #[test]
    fn a_note_of_an_earlier_version_is_still_understood() {
        let test = Test::new();
        test.save("15");
        let note = r#"{"flags":null,"cap":{"number":13,"before":"240","now":["15"]}}"#;
        fs::write(test.path("note"), note).unwrap();
        assert!(test.light.put_back());
        assert!(test.is_as_before());
    }

    #[test]
    fn one_with_files_of_its_own_keeps_them_until_its_next_start() {
        let test = Test::new();
        test.write(&loud("1", "1"));
        let start = Start {
            potato: true,
            ..MUTED
        };
        test.light.for_one(start);
        // Every start has a new one.
        let light = Test::launcher(&test.dir);
        assert_eq!(test.settings(), loud("0", "0"));
        light.for_one(Start {
            muted: false,
            ..start
        });
        assert_eq!(test.settings(), loud("1", "1"));

        // Now the person turns it off in Roblox themself.
        test.write(&loud("0", "0"));
        Test::launcher(&test.dir).for_one(Start::default());
        assert_eq!(test.settings(), loud("0", "0"));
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

    #[cfg(unix)]
    #[test]
    fn it_is_known_if_the_system_lets_nobody_write_there() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let potato = Start {
            potato: true,
            ..Start::default()
        };
        let flags = with_flags(folder.path().join(FLAGS), potato).unwrap();
        let allow = |mode| fs::set_permissions(folder.path(), fs::Permissions::from_mode(mode));
        allow(0o500).unwrap();
        assert_eq!(flags.write(), Err(Refused));
        // Nothing is left to be put back.
        flags.undo().unwrap();
        allow(0o700).unwrap();
        assert_eq!(flags.write(), Ok(()));
        assert!(flags.file.is_file());
        flags.undo().unwrap();
        assert!(!folder.path().join("ClientSettings").exists());
    }

    #[cfg(unix)]
    #[test]
    fn flags_that_have_to_stay_keep_nothing_else_from_working() {
        use std::os::unix::fs::PermissionsExt;
        let test = Test::new();
        let potato = Start {
            potato: true,
            ..Start::default()
        };
        test.start(potato);
        let folder = test.flags_file().parent().unwrap().to_path_buf();
        let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode));
        allow(0o500).unwrap();
        assert!(test.light.put_back());
        test.light.forget();
        assert!(test.light.is_noted());

        // The next one gets its cap all the same.
        test.start(Start {
            fps: Some(15),
            ..Start::default()
        });
        assert!(test.settings().contains(r#""FramerateCap">15<"#));
        assert!(test.light.put_back());
        allow(0o700).unwrap();
        assert!(test.light.put_back());
        test.light.forget();
        assert!(test.is_as_before() && !test.light.is_noted());
    }

    #[test]
    fn without_a_version_only_the_frames_are_limited() {
        let test = Test::new();
        let start = Start {
            vulkan: true,
            potato: true,
            fps: Some(30),
            ..Start::default()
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
