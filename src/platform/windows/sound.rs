//! Mutes hidden Roblox clients, each on its own, as the volume mixer of Windows
//! does it. Never looks inside a client.
//!
//! Windows remembers a few seconds later, and also when the client is gone, that
//! Roblox was muted. Then the next client begins muted, also one that the person
//! opens without the launcher. So every client that was muted here gets its sound
//! back in the end, even after it is gone, and one that begins muted because of
//! that gets it at once.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;
use std::{fs, ptr, thread};

use tokio::sync::oneshot;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::core::Interface;

use crate::platform::processes::{Process, ROBLOX};

const END_WITHIN: Duration = Duration::from_secs(1);

/// Does it on a thread of its own, because what Windows gives out for a client is
/// kept until that client gets its sound back.
pub struct Sound(mpsc::Sender<Wish>);

struct Wish {
    /// Exactly these are to be muted.
    muted: Vec<u32>,
    /// A launcher that didn't end normally may have muted them.
    leftovers: Vec<u32>,
    /// Nothing is muted after this one.
    is_last: bool,
    /// Gets whether sound is still owed.
    done: Box<dyn FnOnce(bool) + Send>,
}

impl Sound {
    /// `marker` is a file that is there as long as Windows may remember that Roblox
    /// was muted here. So the next launcher can undo it if this one can't, because
    /// the computer is switched off, for example.
    pub fn of_roblox(marker: PathBuf) -> Sound {
        Sound::of(ROBLOX, marker)
    }

    fn of(program: &'static str, marker: PathBuf) -> Sound {
        let (wishes, todo) = mpsc::channel::<Wish>();
        thread::spawn(move || {
            // SAFETY: it stays initialized as long as anything from it is used,
            // which is only on this thread. If it fails, so does all that needs it.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let mut mixer = Mixer::new(program, marker);
            for wish in todo {
                mixer.do_it(&wish.muted, &wish.leftovers);
                (wish.done)(mixer.owes());
                if wish.is_last {
                    break;
                }
            }
        });
        Sound(wishes)
    }

    /// Mutes these clients and gives all others back the sound that was taken from
    /// them. Has to be called again and again, because a client begins to play
    /// long after it has opened, and as long as it returns true: then a client may
    /// still begin muted because of this launcher or an earlier one.
    pub async fn mute_only(&self, muted: Vec<u32>) -> bool {
        let (done, owes) = oneshot::channel();
        self.wish(muted, Vec::new(), false, move |now| {
            let _ = done.send(now);
        });
        owes.await.unwrap_or(false)
    }

    /// Gives these their sound back. Doesn't wait for it.
    pub fn give_back(&self, leftovers: Vec<u32>) {
        self.wish(Vec::new(), leftovers, false, |_| {});
    }

    /// Gives everyone their sound back and mutes nobody anymore. Blocks until that
    /// is done, but not for long: Windows may be shutting down.
    pub fn end(&self) {
        let (done, is_done) = mpsc::channel();
        self.wish(Vec::new(), Vec::new(), true, move |_| {
            let _ = done.send(());
        });
        let _ = is_done.recv_timeout(END_WITHIN);
    }

    fn wish(
        &self,
        muted: Vec<u32>,
        leftovers: Vec<u32>,
        is_last: bool,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        // Fails only after the last one.
        let _ = self.0.send(Wish {
            muted,
            leftovers,
            is_last,
            done: Box::new(done),
        });
    }
}

struct Mixer {
    program: &'static str,
    marker: PathBuf,
    /// What was muted here, by the name Windows gives each. Still works when the
    /// client is gone.
    muted: HashMap<String, Voice>,
    /// Those that couldn't get their sound back, because their device is gone. If
    /// it comes again, they are muted on it.
    failed: HashSet<String>,
    /// All of the clients that still run, also on a device that is gone, with
    /// their process ids.
    known: HashMap<String, u32>,
    /// Whether Windows may have remembered at any time that Roblox was muted here.
    is_remembered: bool,
    /// Whether it may still do so, though none of the above is there to undo it.
    is_owed: bool,
}

/// What one client plays on one device.
#[derive(Clone)]
struct Voice {
    pid: u32,
    volume: ISimpleAudioVolume,
}

impl Mixer {
    fn new(program: &'static str, marker: PathBuf) -> Mixer {
        let was_muted = marker.exists();
        Mixer {
            program,
            marker,
            muted: HashMap::new(),
            failed: HashSet::new(),
            known: HashMap::new(),
            is_remembered: was_muted,
            is_owed: was_muted,
        }
    }

    fn owes(&self) -> bool {
        self.is_owed || !self.muted.is_empty() || !self.failed.is_empty()
    }

    fn do_it(&mut self, to_mute: &[u32], leftovers: &[u32]) {
        if !leftovers.is_empty() {
            self.remember();
        }
        // If Windows can't tell, those that are known stay so.
        let mut voices = voices().unwrap_or_default();
        voices.retain(|(name, voice)| self.known.contains_key(name) || self.is_ours(voice.pid));

        self.give_back(to_mute, &voices);
        for (name, voice) in voices {
            let is_new = !self.known.contains_key(&name);
            // Only these, because the person may have muted Roblox too.
            let is_from_here = (is_new && self.is_remembered)
                || self.failed.remove(&name)
                || leftovers.contains(&voice.pid);
            if !to_mute.contains(&voice.pid) {
                if is_from_here && voice.is_muted() && !voice.mute(false) {
                    self.failed.insert(name.clone());
                }
                // Now Windows remembers that Roblox has sound.
                self.is_owed &= !is_new;
            } else if !self.muted.contains_key(&name) && (is_from_here || !voice.is_muted()) {
                self.remember();
                voice.mute(true);
                self.is_owed = false;
                self.muted.insert(name.clone(), voice.clone());
            }
            self.known.insert(name, voice.pid);
        }
        self.forget_ended();
        if !self.owes() {
            // Fails if it isn't there.
            let _ = fs::remove_file(&self.marker);
        }
    }

    /// To all that were muted here and aren't to be anymore.
    fn give_back(&mut self, to_mute: &[u32], voices: &[(String, Voice)]) {
        for (name, voice) in voices {
            // After its device was away it is another one with the same name.
            if let Some(muted) = self.muted.get_mut(name) {
                *muted = voice.clone();
            }
        }
        let done = self
            .muted
            .extract_if(|_, voice| !to_mute.contains(&voice.pid));
        let failed = done.filter(|(_, voice)| !voice.mute(false));
        self.failed.extend(failed.map(|(name, _)| name));
    }

    /// Before anything is muted, or it could be left behind.
    fn remember(&mut self) {
        self.is_remembered = true;
        if !self.owes() {
            // Without it only a sudden end can't be undone.
            let _ = fs::write(&self.marker, "");
        }
    }

    fn forget_ended(&mut self) {
        let program = self.program;
        self.known.retain(|_, &mut pid| is_program(pid, program));
        let known = &self.known;
        let running = self.failed.len();
        self.failed.retain(|name| known.contains_key(name));
        // The next one on that device begins muted.
        self.is_owed |= self.failed.len() < running;
    }

    fn is_ours(&self, pid: u32) -> bool {
        is_program(pid, self.program)
    }
}

/// Windows can use the id of a process that has ended for another program.
fn is_program(pid: u32, name: &str) -> bool {
    Process::open(pid, name, Default::default()).is_some_and(|process| process.is_running())
}

impl Voice {
    fn is_muted(&self) -> bool {
        // SAFETY: a call without arguments. One that is gone only gives an error.
        unsafe { self.volume.GetMute() }.is_ok_and(|muted| muted.as_bool())
    }

    /// False if its device is gone.
    fn mute(&self, on: bool) -> bool {
        // SAFETY: it may be called without a context, and one that is gone only
        // gives an error.
        unsafe { self.volume.SetMute(on, ptr::null()) }.is_ok()
    }
}

/// All that play or could play now, on every device.
fn voices() -> windows::core::Result<Vec<(String, Voice)>> {
    let mut voices = Vec::new();
    // SAFETY: all of it is only used on this thread, which has initialized COM.
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devices.GetCount()? {
            let manager = devices
                .Item(i)
                .and_then(|device| device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None));
            // A device can be unplugged at any moment.
            let Ok(list) = manager.and_then(|manager| manager.GetSessionEnumerator()) else {
                continue;
            };
            for i in 0..list.GetCount().unwrap_or(0) {
                if let Ok(voice) = list
                    .GetSession(i)
                    .and_then(|session| voice(session.cast()?))
                {
                    voices.push(voice);
                }
            }
        }
    }
    Ok(voices)
}

/// # Safety
/// The thread must have initialized COM.
unsafe fn voice(session: IAudioSessionControl2) -> windows::core::Result<(String, Voice)> {
    // SAFETY: the name is a new text that only this function owns and frees.
    unsafe {
        let name = session.GetSessionInstanceIdentifier()?;
        let text = String::from_utf16_lossy(name.as_wide());
        CoTaskMemFree(Some(name.as_ptr().cast()));
        let voice = Voice {
            pid: session.GetProcessId()?,
            volume: session.cast()?,
        };
        Ok((text, voice))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, IAudioClient, IAudioRenderClient,
        eConsole,
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    const PLAYS: &str = "TANDEM_TEST_PLAYS";
    /// Windows saves what it remembers up to 5 seconds later.
    const REMEMBERS_WITHIN: Duration = Duration::from_secs(6);

    #[test]
    #[ignore = "not a test, other tests start it as a program"]
    fn helper() {
        if env::var(PLAYS).is_err() {
            return;
        }
        let is_playing = unsafe { play_silence() };
        let word = if is_playing.is_ok() {
            "ready"
        } else {
            "silent"
        };
        writeln!(std::io::stdout(), "{word}").unwrap();
        thread::sleep(Duration::from_secs(40));
    }

    unsafe fn play_silence() -> windows::core::Result<(IAudioClient, IAudioRenderClient)> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, format, None)?;
            let render: IAudioRenderClient = client.GetService()?;
            let frames = client.GetBufferSize()?;
            render.GetBuffer(frames)?;
            render.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            client.Start()?;
            Ok((client, render))
        }
    }

    /// A program that plays, but only silence.
    struct Player(Child);

    impl Player {
        /// None without a sound device.
        fn start(program: &Path) -> Option<Player> {
            let mut child = Command::new(program)
                .args([
                    "platform::windows::sound::tests::helper",
                    "--exact",
                    "--ignored",
                    "--nocapture",
                ])
                .env(PLAYS, "1")
                .stdout(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .unwrap();
            let lines = BufReader::new(child.stdout.take().unwrap()).lines();
            let player = Player(child);
            let mut lines = lines.map_while(Result::ok);
            let word = lines.find(|line| line.ends_with("ready") || line.ends_with("silent"));
            word?.ends_with("ready").then_some(player)
        }

        fn is_muted(&self) -> bool {
            let pid = self.0.id();
            // The interfaces belong to a thread that has initialized COM.
            let look = move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let voices = voices().unwrap().into_iter();
                let mut own = voices.filter(|(_, voice)| voice.pid == pid);
                own.next().expect("it plays").1.is_muted()
            };
            thread::spawn(look).join().unwrap()
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Every test needs another name: whatever has the same one belongs to its
    /// launcher too.
    fn program(dir: &Path, name: &str) -> PathBuf {
        let program = dir.join(name);
        fs::copy(env::current_exe().unwrap(), &program).unwrap();
        program
    }

    fn marker(dir: &Path) -> PathBuf {
        dir.join("marker")
    }

    /// Two that play. None without a sound device, then there is nothing to test.
    fn two(program: &Path) -> Option<(Player, Player)> {
        let players = Player::start(program).zip(Player::start(program));
        if players.is_none() {
            eprintln!("SKIPPED: this computer has no sound device");
        }
        players
    }

    #[tokio::test]
    async fn only_the_wanted_ones_are_muted() {
        const NAME: &str = "tandem-test-wanted.exe";
        let dir = tempfile::tempdir().unwrap();
        let Some((one, two)) = two(&program(dir.path(), NAME)) else {
            return;
        };
        let sound = Sound::of(NAME, marker(dir.path()));

        assert!(!sound.mute_only(Vec::new()).await);
        assert!(sound.mute_only(vec![one.0.id()]).await);
        assert_eq!((one.is_muted(), two.is_muted()), (true, false));
        assert!(marker(dir.path()).exists());
        assert!(sound.mute_only(vec![two.0.id()]).await);
        assert_eq!((one.is_muted(), two.is_muted()), (false, true));
        assert!(!sound.mute_only(Vec::new()).await);
        assert_eq!((one.is_muted(), two.is_muted()), (false, false));
        assert!(!marker(dir.path()).exists());

        sound.mute_only(vec![one.0.id()]).await;
        sound.end();
        assert!(!one.is_muted());
        assert!(!sound.mute_only(vec![one.0.id()]).await);
        assert!(!one.is_muted());
    }

    #[tokio::test]
    async fn another_program_is_never_muted() {
        const NAME: &str = "tandem-test-player.exe";
        let dir = tempfile::tempdir().unwrap();
        let Some((player, _)) = two(&program(dir.path(), NAME)) else {
            return;
        };
        Sound::of("tandem-test-other.exe", marker(dir.path()))
            .mute_only(vec![player.0.id()])
            .await;
        assert!(!player.is_muted());
    }

    #[tokio::test]
    async fn one_that_the_person_muted_stays_so() {
        const NAME: &str = "tandem-test-person.exe";
        let dir = tempfile::tempdir().unwrap();
        let Some((player, other)) = two(&program(dir.path(), NAME)) else {
            return;
        };
        let sound = Sound::of(NAME, marker(dir.path()));
        // Others are hidden already.
        sound.mute_only(vec![other.0.id()]).await;
        let person = Sound::of(NAME, dir.path().join("person"));
        person.mute_only(vec![player.0.id(), other.0.id()]).await;

        sound.mute_only(vec![player.0.id(), other.0.id()]).await;
        sound.mute_only(Vec::new()).await;
        assert_eq!((player.is_muted(), other.is_muted()), (true, false));

        // After a crash of the launcher it was nobody but the launcher.
        sound.give_back(vec![player.0.id()]);
        sound.mute_only(Vec::new()).await;
        assert!(!player.is_muted());
    }

    /// Without this, Roblox would stay silent after a hidden client is gone.
    #[tokio::test]
    async fn later_ones_have_sound() {
        const NAME: &str = "tandem-test-later.exe";
        let dir = tempfile::tempdir().unwrap();
        let program = program(dir.path(), NAME);
        let Some((one, two)) = two(&program) else {
            return;
        };
        let sound = Sound::of(NAME, marker(dir.path()));
        let hidden = vec![one.0.id(), two.0.id()];
        sound.mute_only(hidden.clone()).await;
        thread::sleep(REMEMBERS_WITHIN);

        // One begins muted while others are hidden.
        let shown = Player::start(&program).unwrap();
        assert!(shown.is_muted(), "Windows doesn't remember it anymore");
        sound.mute_only(hidden).await;
        assert!(!shown.is_muted());

        // Both are gone without having got their sound back.
        drop((one, two));
        assert!(!sound.mute_only(Vec::new()).await);
        drop(shown);
        thread::sleep(REMEMBERS_WITHIN);
        assert!(!Player::start(&program).unwrap().is_muted());
    }

    /// As when the computer is switched off while accounts are hidden.
    #[tokio::test]
    async fn the_next_launcher_undoes_what_a_sudden_end_left() {
        const NAME: &str = "tandem-test-next.exe";
        let dir = tempfile::tempdir().unwrap();
        let program = program(dir.path(), NAME);
        let Some((one, two)) = two(&program) else {
            return;
        };
        let sound = Sound::of(NAME, marker(dir.path()));
        sound.mute_only(vec![one.0.id(), two.0.id()]).await;
        thread::sleep(REMEMBERS_WITHIN);
        drop((sound, one, two));

        let sound = Sound::of(NAME, marker(dir.path()));
        // As long as nothing plays, it can't be undone.
        assert!(sound.mute_only(Vec::new()).await);
        let (shown, hidden) = (Player::start(&program), Player::start(&program));
        let (shown, hidden) = (shown.unwrap(), hidden.unwrap());
        assert!(shown.is_muted(), "Windows doesn't remember it anymore");
        assert!(sound.mute_only(vec![hidden.0.id()]).await);
        assert_eq!((shown.is_muted(), hidden.is_muted()), (false, true));
        assert!(!sound.mute_only(Vec::new()).await);
        assert!(!hidden.is_muted());
        assert!(!marker(dir.path()).exists());
    }
}
