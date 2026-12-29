//! Gives Roblox the sound back that an earlier version took from it.
//!
//! That one muted hidden accounts in the volume mixer. Windows remembers this for the
//! next Roblox too. If the launcher was ended before it could undo it, Roblox would stay
//! silent, and nobody would know why.

use std::path::PathBuf;
use std::time::Duration;
use std::{fs, ptr, thread};

use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::core::Interface;

use super::processes::Process;

/// The file that was there as long as Roblox could be muted.
pub(super) const MARKER: &str = "roblox-is-muted";
/// It can only be undone while a Roblox plays something.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Does nothing without the marker, so mostly.
pub(super) fn give_back(program: &'static str, marker: PathBuf) {
    if !marker.exists() {
        return;
    }
    thread::spawn(move || {
        // SAFETY: it stays initialized as long as anything from it is used, which is
        // only on this thread. If it fails, so does all that needs it.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        while !unmute(program).unwrap_or(false) {
            thread::sleep(LOOK_EVERY);
        }
        let _ = fs::remove_file(marker);
    });
}

/// Whether there was one, and all of them have sound now.
fn unmute(program: &str) -> windows::core::Result<bool> {
    let voices = voices_of(program)?;
    // SAFETY: it may be called without a context, and one that is gone only gives an
    // error.
    let has_sound = |voice: &ISimpleAudioVolume| unsafe { voice.SetMute(false, ptr::null()) };
    let with_sound = voices.iter().filter(|voice| has_sound(voice).is_ok());
    Ok(!voices.is_empty() && with_sound.count() == voices.len())
}

/// All that this program plays or could play now, on every device.
fn voices_of(program: &str) -> windows::core::Result<Vec<ISimpleAudioVolume>> {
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
                let session = list.GetSession(i);
                let Ok(session) = session.and_then(|one| one.cast::<IAudioSessionControl2>())
                else {
                    continue;
                };
                let pid = session.GetProcessId().unwrap_or(0);
                if Process::open(pid, program, Default::default()).is_some()
                    && let Ok(voice) = session.cast()
                {
                    voices.push(voice);
                }
            }
        }
    }
    Ok(voices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::time::Instant;
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, IAudioClient, IAudioRenderClient,
        eConsole,
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    const PLAYS: &str = "TANDEM_TEST_PLAYS";

    #[test]
    #[ignore = "not a test, another test starts it as a program"]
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
        fn start(folder: &Path, name: &str) -> Option<Player> {
            let program = folder.join(name);
            fs::copy(env::current_exe().unwrap(), &program).unwrap();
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
    }

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn what_an_earlier_version_muted_has_sound_again() {
        // Whatever has the same name belongs to it too.
        const ROBLOX: &str = "tandem-test-muted.exe";
        const OTHER: &str = "tandem-test-other.exe";
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join(MARKER);
        let players = [ROBLOX, OTHER].map(|name| Player::start(dir.path(), name));
        if players.iter().any(Option::is_none) {
            eprintln!("SKIPPED: this computer has no sound device");
            return;
        }
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let is_muted = |name| {
            let voices = voices_of(name).unwrap();
            unsafe { voices[0].GetMute() }.unwrap().as_bool()
        };
        for name in [ROBLOX, OTHER] {
            unsafe { voices_of(name).unwrap()[0].SetMute(true, ptr::null()) }.unwrap();
        }

        // Then it was the person.
        give_back(ROBLOX, marker.clone());
        thread::sleep(Duration::from_millis(300));
        assert!(is_muted(ROBLOX));

        fs::write(&marker, "").unwrap();
        give_back(ROBLOX, marker.clone());
        let until = Instant::now() + Duration::from_secs(5);
        while marker.exists() {
            assert!(Instant::now() < until, "it stays muted");
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!([ROBLOX, OTHER].map(is_muted), [false, true]);
    }
}
