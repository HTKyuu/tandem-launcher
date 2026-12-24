//! Mutes hidden Roblox clients, each on its own, as the volume mixer of Windows
//! does it. Never looks inside a client.
//!
//! Windows remembers a few seconds later, and also when the client is gone, that
//! Roblox was muted. Then the next client begins muted, also one that the person
//! opens without the launcher. So every client that was muted here gets its sound
//! back in the end, even after it is gone, and one that begins muted because of
//! that gets it at once.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::{ptr, thread};

use tokio::sync::oneshot;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::core::Interface;

use crate::processes::{Process, ROBLOX};

/// Does it on a thread of its own, because what Windows gives out for a client is
/// kept until that client gets its sound back.
pub struct Sound(mpsc::Sender<Wish>);

struct Wish {
    /// Exactly these are to be muted.
    muted: Vec<u32>,
    /// A launcher that didn't end normally may have muted them.
    leftovers: Vec<u32>,
    done: oneshot::Sender<()>,
}

impl Sound {
    pub fn of_roblox() -> Sound {
        Sound::of(ROBLOX)
    }

    fn of(program: &'static str) -> Sound {
        let (wishes, todo) = mpsc::channel::<Wish>();
        thread::spawn(move || {
            // SAFETY: it stays initialized as long as anything from it is used,
            // which is only on this thread. If it fails, so does all that needs it.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let mut mixer = Mixer::new(program);
            for wish in todo {
                mixer.do_it(&wish.muted, &wish.leftovers);
                let _ = wish.done.send(());
            }
        });
        Sound(wishes)
    }

    /// Mutes these clients and gives all others back the sound that was taken from
    /// them. Has to be called again and again, because a client begins to play
    /// long after it has opened.
    pub async fn mute_only(&self, muted: Vec<u32>) {
        let _ = self.wish(muted, Vec::new()).await;
    }

    /// Gives these their sound back. Doesn't wait for it.
    pub fn give_back(&self, leftovers: Vec<u32>) {
        self.wish(Vec::new(), leftovers);
    }

    fn wish(&self, muted: Vec<u32>, leftovers: Vec<u32>) -> oneshot::Receiver<()> {
        let (done, is_done) = oneshot::channel();
        let _ = self.0.send(Wish {
            muted,
            leftovers,
            done,
        });
        is_done
    }
}

struct Mixer {
    program: &'static str,
    /// What was muted here, by the name Windows gives each. Still works when the
    /// client is gone.
    muted: HashMap<String, Voice>,
    /// Those there were the last time.
    known: HashSet<String>,
    /// Whether Windows may have remembered that Roblox was muted here.
    is_remembered: bool,
}

/// What one client plays on one device.
struct Voice {
    pid: u32,
    volume: ISimpleAudioVolume,
}

impl Mixer {
    fn new(program: &'static str) -> Mixer {
        Mixer {
            program,
            muted: HashMap::new(),
            known: HashSet::new(),
            is_remembered: false,
        }
    }

    fn do_it(&mut self, to_mute: &[u32], leftovers: &[u32]) {
        self.is_remembered |= !leftovers.is_empty();
        // First, so that nobody has to wait for a sound.
        self.muted.retain(|_, voice| {
            let stays = to_mute.contains(&voice.pid);
            if !stays {
                voice.mute(false);
            }
            stays
        });
        let voices = voices().unwrap_or_default();
        let is_remembered = self.is_remembered;
        for (name, voice) in &voices {
            let is_new = !self.known.contains(name);
            let begins_muted = is_new && is_remembered && !to_mute.contains(&voice.pid);
            // Only then, because the person may have muted Roblox too.
            if (begins_muted || leftovers.contains(&voice.pid))
                && voice.is_muted()
                && self.is_ours(voice)
            {
                voice.mute(false);
            }
        }
        self.known = voices.iter().map(|(name, _)| name.clone()).collect();
        for (name, voice) in voices {
            let wanted = to_mute.contains(&voice.pid) && !self.muted.contains_key(&name);
            // One that the person has muted stays so when it is shown.
            if wanted && self.is_ours(&voice) && (is_remembered || !voice.is_muted()) {
                voice.mute(true);
                self.is_remembered = true;
                self.muted.insert(name, voice);
            }
        }
    }

    /// Windows can use the id of a process that has ended for another program.
    fn is_ours(&self, voice: &Voice) -> bool {
        Process::open(voice.pid, self.program, Default::default()).is_some()
    }
}

impl Voice {
    fn is_muted(&self) -> bool {
        // SAFETY: a call without arguments. One that is gone only gives an error.
        unsafe { self.volume.GetMute() }.is_ok_and(|muted| muted.as_bool())
    }

    fn mute(&self, on: bool) {
        // SAFETY: it may be called without a context, and one that is gone only
        // gives an error.
        let _ = unsafe { self.volume.SetMute(on, ptr::null()) };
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
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, IAudioClient, IAudioRenderClient,
        eConsole,
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    const PLAYS: &str = "TANDEM_TEST_PLAYS";
    const NAME: &str = "tandem-test-sound.exe";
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
                    "sound::tests::helper",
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

    /// Windows remembers it for each path, so every test has its own.
    fn program(dir: &Path) -> PathBuf {
        let program = dir.join(NAME);
        fs::copy(env::current_exe().unwrap(), &program).unwrap();
        program
    }

    #[tokio::test]
    async fn only_the_wanted_ones_are_muted() {
        let dir = tempfile::tempdir().unwrap();
        let program = program(dir.path());
        let (Some(one), Some(two)) = (Player::start(&program), Player::start(&program)) else {
            return;
        };
        let sound = Sound::of(NAME);

        sound.mute_only(vec![one.0.id()]).await;
        assert_eq!((one.is_muted(), two.is_muted()), (true, false));
        sound.mute_only(vec![two.0.id()]).await;
        assert_eq!((one.is_muted(), two.is_muted()), (false, true));
        sound.mute_only(Vec::new()).await;
        assert_eq!((one.is_muted(), two.is_muted()), (false, false));
    }

    #[tokio::test]
    async fn another_program_is_never_muted() {
        let dir = tempfile::tempdir().unwrap();
        let Some(player) = Player::start(&program(dir.path())) else {
            return;
        };
        Sound::of("tandem-test-other.exe")
            .mute_only(vec![player.0.id()])
            .await;
        assert!(!player.is_muted());
    }

    #[tokio::test]
    async fn one_that_the_person_muted_stays_so() {
        let dir = tempfile::tempdir().unwrap();
        let Some(player) = Player::start(&program(dir.path())) else {
            return;
        };
        let person = Sound::of(NAME);
        person.mute_only(vec![player.0.id()]).await;

        let sound = Sound::of(NAME);
        sound.mute_only(vec![player.0.id()]).await;
        sound.mute_only(Vec::new()).await;
        assert!(player.is_muted());

        // After a crash of the launcher it was nobody but the launcher.
        sound.give_back(vec![player.0.id()]);
        sound.mute_only(Vec::new()).await;
        assert!(!player.is_muted());
    }

    /// Without this, Roblox would stay silent after a hidden client is gone.
    #[tokio::test]
    async fn later_ones_have_sound() {
        let dir = tempfile::tempdir().unwrap();
        let program = program(dir.path());
        let (Some(one), Some(two)) = (Player::start(&program), Player::start(&program)) else {
            return;
        };
        let sound = Sound::of(NAME);
        let hidden = vec![one.0.id(), two.0.id()];
        sound.mute_only(hidden).await;
        thread::sleep(REMEMBERS_WITHIN);

        // One begins muted while others are hidden.
        let shown = Player::start(&program).unwrap();
        assert!(shown.is_muted(), "Windows doesn't remember it anymore");
        sound.mute_only(vec![one.0.id(), two.0.id()]).await;
        assert!(!shown.is_muted());

        // Both are gone without having got their sound back.
        drop((one, two));
        let began = Instant::now();
        sound.mute_only(Vec::new()).await;
        assert!(began.elapsed() < Duration::from_secs(2));
        drop(shown);
        thread::sleep(REMEMBERS_WITHIN);
        assert!(!Player::start(&program).unwrap().is_muted());
    }
}
