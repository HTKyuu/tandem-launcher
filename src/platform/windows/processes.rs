//! Starts, finds and closes Roblox clients.
//!
//! Never opens a client with rights to its memory: only to wait for its end,
//! read its program name and how much it uses, or end it.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use std::{env, fs};

use tokio::task::spawn_blocking;
use tokio::time::{sleep, timeout};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Foundation::{
    ERROR_NO_MORE_FILES, HANDLE, HWND, LPARAM, UNICODE_STRING, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};
use windows::core::{BOOL, PWSTR};

use super::cores;
use crate::model::Secret;
use crate::platform::quiet::{is_hidden_by_us, is_visible, with_own_window};
use crate::platform::starting::{ALLOCATOR, Launch, new_after};
pub use crate::platform::starting::{Client, StartError};

pub(crate) const ROBLOX: &str = "RobloxPlayerBeta.exe";
/// Runs while Roblox updates itself.
const INSTALLER: &str = "RobloxPlayerInstaller.exe";
/// Roblox starts itself with this when a game is closed or Windows starts, and then
/// waits in the tray without a window. That client has Roblox's lock, and takes over
/// the next link that is opened: the new client ends after 4 to 5 seconds, and the
/// game opens in the old one.
const IN_TRAY: &str = "--launch-to-tray";
/// The most bytes a command line can have on Windows.
const LONGEST_COMMAND: usize = 2 * 32_768;
/// How long a client has to close its windows before it is ended.
const CLOSE_WITHIN: Duration = Duration::from_secs(5);
/// How long Windows may take to end a client.
const END_WITHIN: Duration = Duration::from_secs(1);
const CHECK_EVERY: Duration = Duration::from_millis(100);
/// Every client starts one, which only sends reports when it crashes.
const CRASH_HANDLER: &str = "RobloxCrashHandler.exe";
/// How long after its start a client loses it. Measured: after 12 seconds it goes on.
const CRASH_HANDLER_AFTER: Duration = Duration::from_secs(15);
/// How often it is looked for, in case the client takes long to start.
const CRASH_HANDLER_LOOKS: u32 = 4;

/// The process ids of all Roblox clients, oldest first, but without those that
/// Roblox started for the tray. None if Windows can't tell.
pub async fn clients() -> Option<Vec<u32>> {
    spawn_blocking(list_opened).await.ok().flatten()
}

fn list_opened() -> Option<Vec<u32>> {
    let mut clients = list(ROBLOX)?;
    clients.retain(|&pid| !is_for_tray(pid, ROBLOX));
    Some(clients)
}

fn is_for_tray(pid: u32, name: &str) -> bool {
    Process::open(pid, name, PROCESS_ACCESS_RIGHTS(0)).is_some_and(|process| process.is_for_tray())
}

/// The clients that wait in the tray. One that has a window by now isn't among them,
/// also if this launcher hid it.
pub fn waiting() -> Vec<u32> {
    waiting_among(&list(ROBLOX).unwrap_or_default(), ROBLOX)
}

/// Ends the clients that wait in the tray, but only if no other one is open. Those
/// remember who waits, and every client that starts later would crash because it
/// doesn't find it. Returns those that still wait.
pub fn end_waiting() -> Vec<u32> {
    end_waiting_of(ROBLOX)
}

fn end_waiting_of(name: &str) -> Vec<u32> {
    let open = list(name).unwrap_or_default();
    let mut waiting = waiting_among(&open, name);
    if waiting.len() < open.len() {
        return waiting;
    }
    waiting.retain(|&pid| match Process::open(pid, name, PROCESS_TERMINATE) {
        Some(process) => {
            process.end();
            process.is_running_after(END_WITHIN)
        }
        None => list(name).is_none_or(|open| open.contains(&pid)),
    });
    waiting
}

fn waiting_among(pids: &[u32], name: &str) -> Vec<u32> {
    let mut waiting = pids.to_vec();
    waiting.retain(|&pid| is_for_tray(pid, name));
    let with_window = with_own_window(&waiting);
    waiting.retain(|pid| !with_window.contains(pid));
    waiting
}

/// Whether Roblox is updating itself. None if Windows can't tell.
pub async fn installer_runs() -> Option<bool> {
    let running = spawn_blocking(|| list(INSTALLER)).await.ok().flatten()?;
    Some(!running.is_empty())
}

/// The process ids of all programs with this file name, in the order Windows
/// has them, which is oldest first. `None` if the list isn't complete.
pub(crate) fn list(name: &str) -> Option<Vec<u32>> {
    let programs = list_with_parents(name)?.into_iter();
    Some(programs.map(|(pid, _)| pid).collect())
}

/// The same, each with the process that started it.
fn list_with_parents(name: &str) -> Option<Vec<(u32, u32)>> {
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut pids = Vec::new();
    // SAFETY: the snapshot is a new handle that only `snapshot` owns, and
    // `entry` has its size set and outlives the calls.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let snapshot = OwnedHandle::from_raw_handle(snapshot.0);
        let snapshot = HANDLE(snapshot.as_raw_handle());
        let mut found = Process32FirstW(snapshot, &mut entry);
        while found.is_ok() {
            let file = entry.szExeFile.split(|&unit| unit == 0).next()?;
            if String::from_utf16_lossy(file).eq_ignore_ascii_case(name) {
                pids.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            found = Process32NextW(snapshot, &mut entry);
        }
        let end = found.err()?.code();
        (end == ERROR_NO_MORE_FILES.to_hresult()).then_some(pids)
    }
}

/// Opens the link and returns the new Roblox client once it stays.
///
/// Start one at a time: two at once could both get the same process id.
pub async fn start(launch: &Launch) -> Result<Client, StartError> {
    let (pid, started) = new_after(list_opened, spawn(launch)).await?;
    tokio::spawn(without_crash_handler(pid));
    Ok(Client {
        pid,
        is_direct: pid == started,
        own_logs: Vec::new(),
        first: None,
    })
}

/// Opens the link and takes the program that was started for the client. Several
/// at once are no problem. Only right if the last one from `start` was direct.
pub async fn start_directly(launch: &Launch) -> Result<Client, StartError> {
    let pid = spawn(launch).await.ok_or(StartError::NotInstalled)?;
    tokio::spawn(without_crash_handler(pid));
    Ok(Client {
        pid,
        is_direct: true,
        own_logs: Vec::new(),
        first: None,
    })
}

/// Gives the process id of Roblox's program.
async fn spawn(launch: &Launch) -> Option<u32> {
    let local = env::var_os("LOCALAPPDATA")?;
    let (link, one_core) = (launch.link.clone(), launch.one_core);
    let spawning = spawn_blocking(move || {
        let mut command = command(Path::new(&local), &link)?;
        let started = command.spawn().ok()?;
        if one_core {
            // Before it has looked how many there are.
            cores::keep_on_one(HANDLE(started.as_raw_handle()));
        }
        Some(started.id())
    });
    spawning.await.ok().flatten()
}

/// Ends the crash handler of this client, which only needs memory.
async fn without_crash_handler(client: u32) {
    for _ in 0..CRASH_HANDLER_LOOKS {
        sleep(CRASH_HANDLER_AFTER).await;
        let end = spawn_blocking(move || end_started_by(client, CRASH_HANDLER));
        if end.await.unwrap_or(true) {
            return;
        }
    }
}

/// Ends the programs with this file name that the process has started. False if there
/// are none.
fn end_started_by(parent: u32, name: &str) -> bool {
    let mut programs = list_with_parents(name).unwrap_or_default();
    programs.retain(|&(_, started_by)| started_by == parent);
    for &(pid, _) in &programs {
        if let Some(program) = Process::open(pid, name, PROCESS_TERMINATE) {
            program.end();
        }
    }
    !programs.is_empty()
}

/// The folder of the Roblox that `start` opens.
pub fn current_version() -> Option<PathBuf> {
    version_folder(Path::new(&env::var_os("LOCALAPPDATA")?))
}

/// Whether a version of the Roblox player was installed since then. Studio's
/// versions are in the same folder. `roblox` is Roblox's own one.
pub fn newer_version(roblox: &Path, since: SystemTime) -> bool {
    let versions = fs::read_dir(roblox.join("Versions"));
    versions.into_iter().flatten().flatten().any(|version| {
        let version = version.path();
        let created = version.metadata().and_then(|version| version.created());
        created.is_ok_and(|at| at >= since)
            && version.join(ROBLOX).is_file()
            && !version.join("RobloxStudioBeta.exe").exists()
    })
}

fn version_folder(local: &Path) -> Option<PathBuf> {
    Some(newest_roblox(local)?.parent()?.to_path_buf())
}

/// Opens the link with Roblox's own program, if it is installed. It contains the
/// link, so never print it.
fn command(local: &Path, link: &Secret) -> Option<Command> {
    let mut command = quiet(newest_roblox(local)?);
    command.arg(link.expose()).env(ALLOCATOR.0, ALLOCATOR.1);
    Some(command)
}

/// A program that doesn't get the streams of the terminal this one runs in.
fn quiet(program: PathBuf) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn newest_roblox(local: &Path) -> Option<PathBuf> {
    fs::read_dir(local.join("Roblox/Versions"))
        .ok()?
        .flatten()
        .map(|version| version.path().join(ROBLOX))
        .filter_map(|program| Some((program.metadata().ok()?.modified().ok()?, program)))
        .max()
        .map(|(_, program)| program)
}

/// Closes a Roblox client: first through its windows, and if that takes too
/// long by ending it. Does nothing if the process isn't a Roblox client.
pub async fn close(pid: u32) {
    close_program(pid, ROBLOX, CLOSE_WITHIN).await;
}

async fn close_program(pid: u32, name: &str, within: Duration) {
    let Some(process) = Process::open(pid, name, PROCESS_TERMINATE) else {
        return;
    };
    process.close_windows();
    if timeout(within, process.ended()).await.is_err() {
        process.end();
        let _ = timeout(END_WITHIN, process.ended()).await;
    }
}

/// Returns when this Roblox client is gone, at once if there is none.
pub async fn ended(pid: u32) {
    while !program_ended(pid, ROBLOX).await {
        // Either there is none, or Windows doesn't let us watch it.
        let all = spawn_blocking(|| list(ROBLOX)).await.ok().flatten();
        if all.is_some_and(|open| !open.contains(&pid)) {
            return;
        }
        sleep(Duration::from_secs(1)).await;
    }
}

/// Waits for the end of the program. False if it can't be watched.
async fn program_ended(pid: u32, name: &str) -> bool {
    let Some(process) = Process::open(pid, name, PROCESS_ACCESS_RIGHTS(0)) else {
        return false;
    };
    process.ended().await;
    true
}

/// An open process. Windows doesn't reuse its id while this exists.
pub(crate) struct Process {
    pub(crate) pid: u32,
    handle: OwnedHandle,
}

impl Process {
    /// Opens it if its program has this file name, with the rights to wait for
    /// its end and read that name, and with the `extra` ones.
    pub(crate) fn open(pid: u32, name: &str, extra: PROCESS_ACCESS_RIGHTS) -> Option<Process> {
        let rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | extra;
        // SAFETY: it is a new handle that only the `OwnedHandle` owns.
        let handle = unsafe {
            let handle = OpenProcess(rights, false, pid).ok()?;
            OwnedHandle::from_raw_handle(handle.0)
        };
        let process = Process { pid, handle };
        let program = process.program()?;
        let same = program.file_name()?.eq_ignore_ascii_case(name);
        same.then_some(process)
    }

    pub(crate) fn handle(&self) -> HANDLE {
        HANDLE(self.handle.as_raw_handle())
    }

    fn program(&self) -> Option<PathBuf> {
        // The longest path Windows allows.
        let mut path = vec![0; 32_768];
        let mut length = path.len() as u32;
        // SAFETY: `length` is the size of `path`, and both outlive the call.
        unsafe {
            QueryFullProcessImageNameW(
                self.handle(),
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut length,
            )
        }
        .ok()?;
        Some(OsString::from_wide(&path[..length as usize]).into())
    }

    /// See `IN_TRAY`. The command line itself can hold a login, so it stays in here.
    fn is_for_tray(&self) -> bool {
        // Windows writes the struct and the text it points to behind each other.
        let mut answer = vec![0u64; (size_of::<UNICODE_STRING>() + LONGEST_COMMAND).div_ceil(8)];
        // SAFETY: `answer` has the given size, is aligned for the struct and outlives
        // the call and `line`, which points into it.
        let line = unsafe {
            let filled = NtQueryInformationProcess(
                self.handle(),
                ProcessCommandLineInformation,
                answer.as_mut_ptr().cast(),
                size_of_val(answer.as_slice()) as u32,
                std::ptr::null_mut(),
            );
            if filled.is_err() {
                return false;
            }
            let line = &*answer.as_ptr().cast::<UNICODE_STRING>();
            if line.Buffer.is_null() {
                return false;
            }
            std::slice::from_raw_parts(line.Buffer.0, usize::from(line.Length) / 2)
        };
        let wanted: Vec<u16> = IN_TRAY.encode_utf16().collect();
        line.windows(wanted.len()).any(|part| part == wanted)
    }

    /// How much memory it has, not what is in there.
    pub(crate) fn memory(&self) -> Option<PROCESS_MEMORY_COUNTERS> {
        let mut memory = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of_val(&memory) as u32;
        // SAFETY: the handle has the right to query, and `memory` has the given
        // size and outlives the call.
        unsafe { K32GetProcessMemoryInfo(self.handle(), &mut memory, size) }
            .as_bool()
            .then_some(memory)
    }

    /// How many bytes it has in RAM that it shares with no other process. None if
    /// this Windows doesn't tell.
    pub(crate) fn private_in_ram(&self) -> Option<u64> {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of_val(&memory) as u32;
        // SAFETY: the handle has the right to query, and `memory` has the given
        // size, begins like the smaller struct and outlives the call.
        unsafe { K32GetProcessMemoryInfo(self.handle(), (&raw mut memory).cast(), size) }
            .as_bool()
            .then(|| private_part(&memory))?
    }

    pub(crate) fn is_running(&self) -> bool {
        // SAFETY: the handle is open and has the right to wait.
        unsafe { WaitForSingleObject(self.handle(), 0) == WAIT_TIMEOUT }
    }

    /// Whether it still runs after so long. Blocks until then.
    fn is_running_after(&self, time: Duration) -> bool {
        // SAFETY: the handle is open and has the right to wait.
        unsafe { WaitForSingleObject(self.handle(), time.as_millis() as u32) == WAIT_TIMEOUT }
    }

    async fn ended(&self) {
        while self.is_running() {
            sleep(CHECK_EVERY).await;
        }
    }

    /// Asks its windows to close, as the X in their corner does: the visible
    /// ones and those that `quiet` hid.
    fn close_windows(&self) {
        // SAFETY: `close_window` has the needed signature and gets a process id.
        let _ = unsafe { EnumWindows(Some(close_window), LPARAM(self.pid as isize)) };
    }

    fn end(&self) {
        // Fails only if it just ended by itself.
        // SAFETY: the handle is open and has the right to end the process.
        let _ = unsafe { TerminateProcess(self.handle(), 1) };
    }
}

/// Called for every window on the top level, with a process id in `pid`.
unsafe extern "system" fn close_window(window: HWND, pid: LPARAM) -> BOOL {
    let mut owner = 0;
    // SAFETY: `owner` outlives the call. A window that is gone only gives errors.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut owner));
        if owner as isize == pid.0 && (is_visible(window) || is_hidden_by_us(window)) {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    true.into()
}

/// None if Windows only filled a smaller struct, which older versions do without
/// an error. `cb` is the size of what it filled.
fn private_part(memory: &PROCESS_MEMORY_COUNTERS_EX2) -> Option<u64> {
    let is_whole = memory.cb as usize >= size_of_val(memory);
    is_whole.then_some(memory.PrivateWorkingSetSize as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::starting::{START_WAITS, first_list, wait_for_new};
    use std::fs::File;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Child;
    use std::thread;
    use std::time::SystemTime;
    use tokio::time::Instant;

    use windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, GetMessageW, MSG, SW_HIDE, SW_SHOWMINNOACTIVE, ShowWindow,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::w;

    const SOON: Duration = Duration::from_secs(5);
    const HELPER_MODE: &str = "TANDEM_TEST_HELPER";
    const HELPER_ARGS: [&str; 3] = [
        "--exact",
        "platform::windows::processes::tests::helper",
        "--ignored",
    ];
    const CLOSED_ITSELF: i32 = 7;

    #[test]
    fn only_what_a_client_started_itself_is_ended_with_it() {
        const NAME: &str = "PING.EXE";
        let mut child = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(!end_started_by(child.id(), NAME));
        assert!(child.try_wait().unwrap().is_none());
        assert!(end_started_by(std::process::id(), NAME));
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }

    #[test]
    fn sees_a_player_that_was_just_installed() {
        let dir = tempfile::tempdir().unwrap();
        let versions = dir.path().join("Versions");
        fs::create_dir(&versions).unwrap();
        let install = |version: &str, programs: &[&str]| {
            let folder = versions.join(version);
            fs::create_dir(&folder).unwrap();
            for program in programs {
                fs::write(folder.join(program), "").unwrap();
            }
        };
        let now = SystemTime::now();
        let before = now - Duration::from_secs(60);
        assert!(!newer_version(&dir.path().join("missing"), before));

        install("version-a", &["RobloxStudioBeta.exe"]);
        install(
            "version-b",
            &["RobloxStudioBeta.exe", "RobloxPlayerBeta.exe"],
        );
        install("version-c", &[]);
        fs::write(versions.join("RobloxPlayerBeta.exe"), "").unwrap();
        assert!(!newer_version(dir.path(), before));

        install("version-d", &["RobloxPlayerBeta.exe"]);
        assert!(newer_version(dir.path(), before));
        assert!(!newer_version(dir.path(), now + Duration::from_secs(60)));
    }

    #[test]
    fn an_older_windows_does_not_tell_the_private_part() {
        let filled = |size: usize, private| PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size as u32,
            PrivateWorkingSetSize: private,
            ..Default::default()
        };
        let whole = size_of::<PROCESS_MEMORY_COUNTERS_EX2>();
        let older = size_of::<PROCESS_MEMORY_COUNTERS_EX>();
        assert_eq!(private_part(&filled(whole, 300)), Some(300));
        assert_eq!(private_part(&filled(older, 0)), None);
    }

    /// A program with a window that these tests may close: this test program,
    /// started again with only `helper` to run.
    struct Helper(Child);

    impl Helper {
        fn start(mode: &str) -> Helper {
            Helper::start_from(&env::current_exe().unwrap(), mode, None)
        }

        /// The test runner takes `more` for the name of one more test.
        fn start_from(program: &Path, mode: &str, more: Option<&str>) -> Helper {
            let mut child = Command::new(program)
                .args(HELPER_ARGS)
                .args(more.map(|more| ["--", more]).into_iter().flatten())
                .env(HELPER_MODE, mode)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let output = BufReader::new(child.stdout.take().unwrap());
            let helper = Helper(child);
            assert!(
                output.lines().any(|line| line.unwrap().contains("ready")),
                "the helper didn't start"
            );
            helper
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }

        fn is_running(&mut self) -> bool {
            self.0.try_wait().unwrap().is_none()
        }

        fn exit_code(&mut self) -> Option<i32> {
            self.0.wait().unwrap().code()
        }
    }

    impl Drop for Helper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    #[ignore = "not a test, other tests start it as a program"]
    fn helper() {
        let Ok(mode) = env::var(HELPER_MODE) else {
            return;
        };
        thread::spawn(|| {
            thread::sleep(Duration::from_secs(30));
            std::process::exit(1);
        });
        match mode.as_str() {
            "starter" => {
                let mut program = quiet(env::current_exe().unwrap());
                program.args(HELPER_ARGS).env(HELPER_MODE, "talker");
                let code = program.status().unwrap().code();
                writeln!(std::io::stdout(), "it got {code:?}").unwrap();
                return;
            }
            "talker" => {
                writeln!(std::io::stdout(), "to stdout").unwrap();
                writeln!(std::io::stderr(), "to stderr").unwrap();
                let mut typed = Vec::new();
                std::io::stdin().read_to_end(&mut typed).unwrap();
                std::process::exit(typed.len() as i32);
            }
            _ => {}
        }
        // Visible to Windows, but off the screen and without taking the focus.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Tandem test"),
                WS_POPUP | WS_VISIBLE,
                -32000,
                -32000,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        if mode == "windowless" {
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
        }
        if mode == "hidden" {
            // The way `quiet` leaves it.
            for how in [SW_SHOWMINNOACTIVE, SW_HIDE] {
                let _ = unsafe { ShowWindow(window, how) };
            }
        }
        // Not `println!`, whose output the test runner holds back.
        writeln!(std::io::stdout(), "ready").unwrap();

        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
            if message.message == WM_CLOSE && mode != "stubborn" {
                std::process::exit(CLOSED_ITSELF);
            }
        }
    }

    /// The file name of this program and so of every `Helper`.
    fn own_name() -> String {
        let path = env::current_exe().unwrap();
        path.file_name().unwrap().to_str().unwrap().to_string()
    }

    #[test]
    fn lists_processes_by_exact_name() {
        let own = std::process::id();
        let name = own_name();

        assert!(list(&name).unwrap().contains(&own));
        assert!(list(&name.to_uppercase()).unwrap().contains(&own));
        assert!(!list(&name[1..]).unwrap().contains(&own));
        assert!(!list(&name[..name.len() - 1]).unwrap().contains(&own));
        assert!(!list(ROBLOX).unwrap().contains(&own));
    }

    /// This program under another name, so that the helpers of other tests don't count.
    fn copy_as(dir: &Path, name: &str) -> PathBuf {
        let program = dir.join(name);
        fs::copy(env::current_exe().unwrap(), &program).unwrap();
        program
    }

    #[test]
    fn one_in_the_tray_is_only_ended_if_nothing_else_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let name = "tandem-test-tray.exe";
        let program = copy_as(dir.path(), name);
        let mut waiting = Helper::start_from(&program, "windowless", Some(IN_TRAY));
        let mut open = Helper::start_from(&program, "polite", None);
        assert!(is_for_tray(waiting.pid(), name));
        assert!(!is_for_tray(open.pid(), name));
        assert!(!is_for_tray(waiting.pid(), ROBLOX));

        assert_eq!(end_waiting_of(name), [waiting.pid()]);
        assert!(waiting.is_running() && open.is_running());

        open.0.kill().unwrap();
        open.0.wait().unwrap();
        assert!(end_waiting_of(name).is_empty());
        assert!(!waiting.is_running());
    }

    #[test]
    fn one_from_the_tray_with_a_window_does_not_wait() {
        let dir = tempfile::tempdir().unwrap();
        let name = "tandem-test-tray-game.exe";
        let program = copy_as(dir.path(), name);
        for mode in ["polite", "hidden"] {
            let mut game = Helper::start_from(&program, mode, Some(IN_TRAY));
            assert!(is_for_tray(game.pid(), name), "{mode}");

            assert!(end_waiting_of(name).is_empty(), "{mode}");
            assert!(game.is_running(), "{mode}");
        }
    }

    #[tokio::test]
    async fn closes_a_program_through_its_window() {
        for mode in ["polite", "hidden"] {
            let mut helper = Helper::start(mode);
            let started = Instant::now();

            close_program(helper.pid(), &own_name(), Duration::from_secs(20)).await;

            assert!(started.elapsed() < Duration::from_secs(10), "{mode}");
            assert_eq!(helper.exit_code(), Some(CLOSED_ITSELF), "{mode}");
        }
    }

    #[tokio::test]
    async fn ends_a_program_that_does_not_close() {
        let mut helper = Helper::start("stubborn");
        let within = Duration::from_millis(400);
        let started = Instant::now();

        close_program(helper.pid(), &own_name(), within).await;

        assert!(!helper.is_running());
        assert!(started.elapsed() >= within);
        assert_ne!(helper.exit_code(), Some(CLOSED_ITSELF));
    }

    #[tokio::test]
    async fn leaves_a_program_with_another_name_alone() {
        let mut helper = Helper::start("polite");

        timeout(Duration::from_secs(2), close(helper.pid()))
            .await
            .expect("it waited for a program that isn't Roblox");

        // Time enough to react if it had been told to close.
        sleep(Duration::from_millis(300)).await;
        assert!(helper.is_running());
    }

    #[tokio::test]
    async fn tells_when_a_program_ended() {
        let mut helper = Helper::start("stubborn");
        let pid = helper.pid();
        let name = own_name();
        let waiting = tokio::spawn(async move { program_ended(pid, &name).await });
        sleep(Duration::from_millis(300)).await;
        assert!(!waiting.is_finished());

        helper.0.kill().unwrap();
        assert!(timeout(SOON, waiting).await.unwrap().unwrap());

        // The helper still holds its handle, so this process id isn't reused.
        timeout(SOON, program_ended(pid, &own_name()))
            .await
            .expect("it waited for a process that is already gone");
    }

    #[tokio::test]
    async fn another_program_counts_as_ended() {
        let helper = Helper::start("stubborn");

        timeout(SOON, ended(helper.pid()))
            .await
            .expect("it waited for a program that isn't Roblox");
    }

    /// Waits for a new process while time is only simulated. `running` gives
    /// the process ids after that many milliseconds.
    async fn wait_with(
        old: &[u32],
        running: impl Fn(u128) -> Option<Vec<u32>>,
    ) -> (Result<u32, StartError>, Duration) {
        let started = Instant::now();
        let list = || running(started.elapsed().as_millis());
        let found = wait_for_new(old.to_vec(), list, START_WAITS).await;
        (found, started.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn takes_a_new_process_that_stays() {
        let (found, after) = wait_with(&[1, 2], |ms| match ms {
            0..60_000 => Some(vec![1, 2]),
            _ => Some(vec![1, 2, 3]),
        })
        .await;

        assert_eq!(found, Ok(3));
        assert!(after >= Duration::from_secs(62), "{after:?}");
        assert!(after < Duration::from_secs(63), "{after:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_came_late_counts_as_old() {
        // The first start gives up, and its client 2 comes 5 seconds later.
        let started = Instant::now();
        let list = || {
            Some(match started.elapsed().as_secs() {
                0..125 => vec![1],
                125..140 => vec![1, 2],
                _ => vec![1, 2, 3],
            })
        };
        let found = new_after(list, async { Some(()) }).await;
        assert_eq!(found, Err(StartError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(125));

        sleep(Duration::from_secs(10)).await;
        let found = new_after(list, async { Some("opened") }).await;

        assert_eq!(found, Ok((3, "opened")));
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_comes_while_opening_is_new() {
        let started = Instant::now();
        let list = || Some(vec![1, 2][..1 + started.elapsed().as_secs().min(1) as usize].to_vec());
        let open = async {
            sleep(Duration::from_secs(2)).await;
            Some(())
        };

        assert_eq!(new_after(list, open).await, Ok((2, ())));
        let failed = new_after(list, async { None::<()> }).await;
        assert_eq!(failed, Err(StartError::NotInstalled));
    }

    #[tokio::test(start_paused = true)]
    async fn takes_the_newest_process_that_stays() {
        // 3 ends early, 5 is newer than 4 and 6 ends early.
        let (found, _) = wait_with(&[9], |ms| match ms {
            0..1_000 => Some(vec![9, 3]),
            1_000..2_000 => Some(vec![9, 4]),
            2_000..3_500 => Some(vec![9, 4, 5]),
            3_500..5_000 => Some(vec![9, 4, 5, 6]),
            _ => Some(vec![9, 4, 5]),
        })
        .await;

        assert_eq!(found, Ok(5));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_list_does_not_make_processes_new() {
        let (found, _) = wait_with(&[1], |ms| match ms {
            0..1_000 => Some(vec![1]),
            1_000..2_000 => None,
            _ => Some(vec![1, 2]),
        })
        .await;

        assert_eq!(found, Ok(2));
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_when_the_list_keeps_failing() {
        // Also if there was a new process before, even one just in time.
        for fails_from in [0, 1_000, START_WAITS.limit.as_millis() - 100] {
            let (found, after) = wait_with(&[1], |ms| {
                let new = if ms + 1_000 < fails_from {
                    vec![1]
                } else {
                    vec![1, 2]
                };
                (ms < fails_from).then_some(new)
            })
            .await;

            assert_eq!(found, Err(StartError::TimedOut));
            assert!(after >= START_WAITS.limit, "{after:?}");
            assert!(after < START_WAITS.limit + SOON, "{after:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_first_list_is_tried_again() {
        let started = Instant::now();
        let list =
            |works_after: Duration| move || (started.elapsed() >= works_after).then(|| vec![1]);

        let old = first_list(list(Duration::from_secs(1)), START_WAITS).await;
        assert_eq!(old, Ok(vec![1]));
        assert!(started.elapsed() < Duration::from_secs(2));

        let old = first_list(list(Duration::MAX), START_WAITS).await;
        assert_eq!(old, Err(StartError::TimedOut));
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_when_nothing_new_stays() {
        let (found, after) = wait_with(&[1], |_| Some(vec![1])).await;
        assert_eq!(found, Err(StartError::TimedOut));
        assert!(after >= START_WAITS.limit, "{after:?}");
        assert!(after < START_WAITS.limit + SOON, "{after:?}");

        // Every process ends after a second and the next one starts.
        let (found, after) = wait_with(&[1], |ms| Some(vec![1, 2 + (ms / 1_000) as u32])).await;
        assert_eq!(found, Err(StartError::TimedOut));
        assert!(after < START_WAITS.limit + SOON, "{after:?}");
    }

    #[test]
    fn started_programs_dont_use_our_terminal() {
        let mut starter = Command::new(env::current_exe().unwrap())
            .args(HELPER_ARGS)
            .env(HELPER_MODE, "starter")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        starter.stdin.take().unwrap().write_all(b"abc").unwrap();
        let output = starter.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        // The exit code is the number of bytes it could read.
        assert!(stdout.contains("it got Some(0)"), "{stdout}{stderr}");
        assert!(!stdout.contains("to stdout"), "{stdout}");
        assert!(!stderr.contains("to stderr"), "{stderr}");
    }

    fn install(local: &Path, program: &str, age: Duration) -> PathBuf {
        let path = local.join(program);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = File::create(&path).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
        path
    }

    #[test]
    fn opens_the_link_with_the_newest_roblox() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path();
        let link = Secret::new("roblox-player:1+a&b");
        // Other launchers have their own copy.
        let day = Duration::from_secs(24 * 60 * 60);
        install(local, "Fishstrap/Fishstrap.exe", day);
        assert!(command(local, &link).is_none());
        assert_eq!(version_folder(local), None);

        let versions = "Roblox/Versions";
        install(local, &format!("{versions}/version-c/{ROBLOX}"), day * 2);
        let studio = format!("{versions}/version-a/RobloxStudioBeta.exe");
        install(local, &studio, day / 2);
        let newest = install(local, &format!("{versions}/version-b/{ROBLOX}"), day);

        let command = command(local, &link).unwrap();
        assert_eq!(command.get_program(), newest);
        assert_eq!(command.get_args().collect::<Vec<_>>(), [link.expose()]);
        assert_eq!(version_folder(local).as_deref(), newest.parent());
    }
}
