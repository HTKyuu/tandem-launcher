//! Hides Roblox clients so that they need less of the computer.
//!
//! Uses only what Windows offers for every program: showing and hiding its
//! windows, its priority and freeing memory it isn't using. Never looks inside
//! a client.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Memory::{
    QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MAX_ENABLE,
    QUOTA_LIMITS_HARDWS_MIN_DISABLE, SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::Threading::{
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    ProcessPowerThrottling, SetPriorityClass, SetProcessInformation, SetProcessWorkingSetSize,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SHOW_WINDOW_CMD, SW_HIDE, SW_RESTORE, SW_SHOWMINNOACTIVE, SetForegroundWindow,
    ShowWindowAsync, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};
use windows::core::BOOL;

use super::{cores, sound};
use crate::IDENTIFIER;
use crate::platform::processes::{Process, ROBLOX, list};
use crate::platform::{WindowSize, folders, visit};

/// What Windows would keep in RAM at least. Roblox always has more.
const LEAST_RAM: usize = 1024 * 1024;

/// How large a window is, in the pixels of all screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowArea {
    Exact(RECT),
    /// It is minimized, and fills its screen once it is restored. That is the
    /// screen with this area, which it had before it was maximized.
    Maximized(RECT),
}

/// Only Linux has something to turn on for that.
pub fn merging_hint() -> Option<&'static str> {
    None
}

/// What the settings say below the limit.
pub fn ram_limit_hint() -> &'static str {
    "Hidden only"
}

/// A client, safe against a reused process id: keeps its handle open.
pub struct Client(Process);

impl Client {
    /// None if it is gone or its program isn't RobloxPlayerBeta.exe.
    pub fn open(pid: u32) -> Option<Client> {
        Client::open_program(pid, ROBLOX)
    }

    fn open_program(pid: u32, name: &str) -> Option<Client> {
        let process = Process::open(pid, name, PROCESS_SET_INFORMATION | PROCESS_SET_QUOTA)?;
        process.is_running().then_some(Client(process))
    }

    /// Minimizes its windows, takes them off the taskbar, low priority,
    /// efficiency mode.
    pub fn hide(&self) {
        for window in self.windows() {
            // Only a minimized window isn't drawn, a hidden one still is.
            show_window(window, SW_SHOWMINNOACTIVE);
            show_window(window, SW_HIDE);
        }
        self.set_priority(IDLE_PRIORITY_CLASS);
        self.set_efficiency_mode(true);
    }

    /// Undoes all of it and brings the window to the front.
    pub fn show(&self) {
        if let Some(front) = self.bring_back() {
            // SAFETY: a window that is gone only gives an error.
            let _ = unsafe { SetForegroundWindow(front) };
        }
    }

    /// Undoes `hide`, but leaves its windows minimized on the taskbar.
    pub fn put_back(&self) {
        self.full_power();
        minimize(&self.windows());
    }

    /// Undoes `hide` and returns the window that belongs in front.
    pub(crate) fn bring_back(&self) -> Option<HWND> {
        self.full_power();
        let windows = self.windows();
        // Restoring a window that isn't minimized would make a maximized one
        // small.
        minimize(&windows);
        for &window in &windows {
            show_window(window, SW_RESTORE);
        }
        windows.first().copied()
    }

    /// Frees memory it isn't using if more than `above` bytes are in RAM.
    pub fn trim(&self, above: u64) {
        if self.in_ram().is_some_and(|bytes| bytes > above) {
            // This special size only frees memory, it sets no limit.
            // SAFETY: the handle is open and has the right to set quotas.
            let _ = unsafe { SetProcessWorkingSetSize(self.0.handle(), usize::MAX, usize::MAX) };
        }
    }

    /// It never has more than so many bytes in RAM from now on: Windows moves the
    /// rest to the page file, and back when it is needed. None ends that. Showing
    /// it does too.
    pub fn limit_ram(&self, most: Option<u64>) {
        let (most, limit) = match most {
            Some(most) => (most as usize, QUOTA_LIMITS_HARDWS_MAX_ENABLE),
            // Then the number means nothing, but there has to be one.
            None => (2 * LEAST_RAM, QUOTA_LIMITS_HARDWS_MAX_DISABLE),
        };
        let flags = QUOTA_LIMITS_HARDWS_MIN_DISABLE | limit;
        // Fails only if the client just ended.
        // SAFETY: the handle is open and has the right to set quotas.
        let _ = unsafe {
            SetProcessWorkingSetSizeEx(self.0.handle(), LEAST_RAM, most.max(2 * LEAST_RAM), flags)
        };
    }

    /// From now on it runs on a single processor core, or on all again. Showing it ends
    /// that too.
    pub fn one_core(&self, on: bool) {
        if on {
            cores::keep_on_one(self.0.handle());
        } else {
            cores::give_all(self.0.handle());
        }
    }

    /// Of the front one of its windows. Of a minimized one, also if `hide` hid it,
    /// the area it has once it is restored.
    pub fn window_area(&self) -> Option<WindowArea> {
        area_of(*self.windows().first()?)
    }

    /// The size of that area.
    pub fn window_size(&self) -> Option<WindowSize> {
        match self.window_area()? {
            WindowArea::Exact(area) => window_size_of(area),
            WindowArea::Maximized(before) => screen_with(before),
        }
    }

    pub(crate) fn front_window(&self) -> Option<HWND> {
        self.windows().first().copied()
    }

    /// Its window if a person can have it on the screen now.
    pub(crate) fn shown_window(&self) -> Option<HWND> {
        self.front_window().filter(|&window| visit::is_open(window))
    }

    /// The windows that are visible or that `hide` hid.
    fn windows(&self) -> Vec<HWND> {
        windows_to_hide(&[self.0.pid])
    }

    pub(crate) fn full_power(&self) {
        self.set_priority(NORMAL_PRIORITY_CLASS);
        self.set_efficiency_mode(false);
        self.limit_ram(None);
        self.one_core(false);
    }

    fn set_priority(&self, priority: PROCESS_CREATION_FLAGS) {
        // Fails only if the client just ended.
        // SAFETY: the handle is open and has the right to set information.
        let _ = unsafe { SetPriorityClass(self.0.handle(), priority) };
    }

    fn set_efficiency_mode(&self, on: bool) {
        // Without the bit in both masks Windows decides, as it does by default.
        let speed = if on {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        };
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: speed,
            StateMask: speed,
        };
        // SAFETY: the handle has the right to set information, and `state` has
        // the given size and outlives the call.
        let _ = unsafe {
            SetProcessInformation(
                self.0.handle(),
                ProcessPowerThrottling,
                (&raw const state).cast(),
                size_of_val(&state) as u32,
            )
        };
    }

    pub(crate) fn pid(&self) -> u32 {
        self.0.pid
    }

    /// How many bytes Windows has reserved for it.
    pub(crate) fn reserved(&self) -> Option<u64> {
        Some(self.0.memory()?.PagefileUsage as u64)
    }

    /// How many bytes it has in RAM.
    fn in_ram(&self) -> Option<u64> {
        Some(self.0.memory()?.WorkingSetSize as u64)
    }
}

/// Those of the processes that have a window on the screen or minimized on the
/// taskbar. Goes through the windows only once, however many processes it is
/// asked about.
pub fn with_visible_window(pids: &[u32]) -> Vec<u32> {
    with_window(pids, is_visible)
}

/// The same, and also those whose window `Client::hide` hid.
pub(crate) fn with_own_window(pids: &[u32]) -> Vec<u32> {
    with_window(pids, |window| is_visible(window) || is_hidden_by_us(window))
}

fn with_window(pids: &[u32], counts: impl Fn(HWND) -> bool) -> Vec<u32> {
    let mut windows = windows_of_all(pids);
    windows.retain(|&(_, window)| counts(window));
    let mut found: Vec<u32> = windows.into_iter().map(|(pid, _)| pid).collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// Puts every hidden Roblox window back on the taskbar, makes one solid that was just
/// visited and gives every client full power, for after a crash.
pub fn show_leftovers() {
    show_leftovers_of(ROBLOX);
    sound::give_back(ROBLOX, folders::data().join(IDENTIFIER).join(sound::MARKER));
}

fn show_leftovers_of(name: &str) {
    let clients = list(name).unwrap_or_default();
    for client in clients
        .into_iter()
        .filter_map(|pid| Client::open_program(pid, name))
    {
        // Also one without a hidden window: it may have opened it after `hide`.
        client.full_power();
        let mut hidden = windows_of(client.0.pid);
        hidden.iter().copied().for_each(visit::solid_if_left);
        hidden.retain(|&window| is_hidden_by_us(window));
        minimize(&hidden);
    }
}

/// Puts the windows on the taskbar, also hidden ones.
fn minimize(windows: &[HWND]) {
    for &window in windows {
        show_window(window, SW_SHOWMINNOACTIVE);
    }
}

/// Tells the window without waiting for it, because its program may hang. It
/// does everything it is told in this order.
fn show_window(window: HWND, how: SHOW_WINDOW_CMD) {
    // SAFETY: a window that is gone only gives an error.
    let _ = unsafe { ShowWindowAsync(window, how) };
}

/// Where the window is, or where it goes once it is restored.
fn area_of(window: HWND) -> Option<WindowArea> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut area = RECT::default();
    // SAFETY: both outlive the calls, and `placement` has its size set. A window
    // that is gone only gives an error.
    unsafe {
        if IsIconic(window).as_bool() {
            GetWindowPlacement(window, &mut placement).ok()?;
            area = placement.rcNormalPosition;
            if placement.flags.contains(WPF_RESTORETOMAXIMIZED) {
                return Some(WindowArea::Maximized(area));
            }
        } else {
            GetWindowRect(window, &mut area).ok()?;
        }
    }
    Some(WindowArea::Exact(area))
}

fn window_size_of(area: RECT) -> Option<WindowSize> {
    Some(WindowSize {
        width: u32::try_from(area.right - area.left).ok()?,
        height: u32::try_from(area.bottom - area.top).ok()?,
    })
}

/// The size of the screen the middle of this area is on, without the taskbar.
fn screen_with(area: RECT) -> Option<WindowSize> {
    let middle = POINT {
        x: area.left.midpoint(area.right),
        y: area.top.midpoint(area.bottom),
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` says its size and outlives the call.
    unsafe {
        let screen = MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(screen, &mut info).as_bool()
    }
    .then(|| window_size_of(info.rcWork))?
}

pub(crate) fn is_visible(window: HWND) -> bool {
    // SAFETY: a window that is gone only gives false.
    unsafe { IsWindowVisible(window).as_bool() }
}

/// Only `Client::hide` leaves a window minimized and hidden. A helper window
/// that was never visible isn't minimized. This also holds after a crash.
pub(crate) fn is_hidden_by_us(window: HWND) -> bool {
    // SAFETY: a window that is gone only gives false.
    !is_visible(window) && unsafe { IsIconic(window).as_bool() }
}

/// The windows of these processes that are visible or that `Client::hide` hid.
pub(crate) fn windows_to_hide(pids: &[u32]) -> Vec<HWND> {
    let windows = windows_of_all(pids).into_iter().map(|(_, window)| window);
    windows
        .filter(|&window| is_visible(window) || is_hidden_by_us(window))
        .collect()
}

/// All windows of the process on the top level, the front one first.
fn windows_of(pid: u32) -> Vec<HWND> {
    let windows = windows_of_all(&[pid]).into_iter();
    windows.map(|(_, window)| window).collect()
}

/// The same for several processes at once, each window with its process.
fn windows_of_all(pids: &[u32]) -> Vec<(u32, HWND)> {
    let mut search = Search {
        pids,
        found: Vec::new(),
    };
    // SAFETY: `add_window` has the needed signature and gets a `Search` that
    // outlives the call and that nothing else uses meanwhile.
    let _ = unsafe { EnumWindows(Some(add_window), LPARAM(&raw mut search as isize)) };
    search.found
}

struct Search<'a> {
    pids: &'a [u32],
    found: Vec<(u32, HWND)>,
}

/// Called for every window on the top level, with a `Search` in `search`.
unsafe extern "system" fn add_window(window: HWND, search: LPARAM) -> BOOL {
    let mut owner = 0;
    // SAFETY: `windows_of_all` gives a valid `Search`, and `owner` outlives the
    // call. A window that is gone only gives an error.
    unsafe {
        let search = &mut *(search.0 as *mut Search);
        GetWindowThreadProcessId(window, Some(&mut owner));
        if search.pids.contains(&owner) {
            search.found.push((owner, window));
        }
    }
    true.into()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::platform::drawing::Drawing;
    use std::io::{BufRead, BufReader, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};
    use std::{env, fs, thread};

    use windows::Win32::Foundation::{COLORREF, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::System::Memory::GetProcessWorkingSetSizeEx;
    use windows::Win32::System::Threading::{
        GetCurrentThreadId, GetPriorityClass, GetProcessInformation,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GCLP_HBRBACKGROUND,
        GWLP_USERDATA, GWLP_WNDPROC, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
        GetWindowTextW, HCBT_ACTIVATE, HWND_TOPMOST, IsZoomed, MINMAXINFO, MSG, SW_MAXIMIZE,
        SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendMessageW, SetClassLongPtrW,
        SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW, ShowWindow, WH_CBT, WM_APP,
        WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::{PCWSTR, w};

    const HELPER_MODE: &str = "TANDEM_TEST_QUIET";
    const HELPER_ARGS: [&str; 3] = [
        "--exact",
        "platform::windows::quiet::tests::helper",
        "--ignored",
    ];
    const SOON: Duration = Duration::from_secs(5);
    /// Time enough for a window to do everything it was told.
    pub const SETTLED: Duration = Duration::from_millis(400);
    const MB: u64 = 1024 * 1024;
    /// How much a helper has in RAM at least.
    const BALLAST: u64 = 100 * MB;

    const MAIN: &str = "Tandem test";
    const TITLED_HELPER: &str = "Tandem test helper window";

    /// A program with windows that these tests may hide: this test program,
    /// started again with only `helper` to run.
    pub struct Helper(Child);

    impl Helper {
        pub fn start(mode: &str) -> Helper {
            Helper::start_from(&env::current_exe().unwrap(), mode)
        }

        fn start_from(program: &Path, mode: &str) -> Helper {
            let mut child = Command::new(program)
                .args(HELPER_ARGS)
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

        pub fn pid(&self) -> u32 {
            self.0.id()
        }

        pub fn client(&self) -> Client {
            Client::open_program(self.pid(), &own_name()).unwrap()
        }

        /// Its window with this title.
        fn window(&self, title: &str) -> HWND {
            windows_of(self.pid())
                .into_iter()
                .find(|&window| title_of(window) == title)
                .unwrap()
        }

        pub fn main(&self) -> State {
            state(self.main_window())
        }

        pub fn main_window(&self) -> HWND {
            self.window(MAIN)
        }

        /// What it got since the last call: its last click, or else the codes of the
        /// keys, 8 bits each.
        pub fn input(&self) -> isize {
            let window = self.main_window();
            unsafe { SendMessageW(window, WM_APP, None, None) }.0
        }
    }

    impl Drop for Helper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct State {
        pub visible: bool,
        pub minimized: bool,
        pub maximized: bool,
    }

    pub const SHOWN: State = State {
        visible: true,
        minimized: false,
        maximized: false,
    };
    pub const HIDDEN: State = State {
        visible: false,
        minimized: true,
        maximized: false,
    };
    const NEVER_SHOWN: State = State {
        visible: false,
        minimized: false,
        maximized: false,
    };

    fn state(window: HWND) -> State {
        unsafe {
            State {
                visible: IsWindowVisible(window).as_bool(),
                minimized: IsIconic(window).as_bool(),
                maximized: IsZoomed(window).as_bool(),
            }
        }
    }

    fn title_of(window: HWND) -> String {
        let mut title = [0; 64];
        let length = unsafe { GetWindowTextW(window, &mut title) };
        String::from_utf16_lossy(&title[..length as usize])
    }

    /// Whether it has low priority, and whether it is in efficiency mode.
    pub fn slowed(client: &Client) -> (bool, bool) {
        let mut throttling = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        let priority = unsafe {
            GetProcessInformation(
                client.0.handle(),
                ProcessPowerThrottling,
                (&raw mut throttling).cast(),
                size_of_val(&throttling) as u32,
            )
            .unwrap();
            GetPriorityClass(client.0.handle())
        };
        (
            priority == IDLE_PRIORITY_CLASS.0,
            throttling.StateMask == PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        )
    }

    pub fn is_limited(client: &Client) -> bool {
        let (mut least, mut most, mut flags) = (0, 0, 0);
        unsafe { GetProcessWorkingSetSizeEx(client.0.handle(), &mut least, &mut most, &mut flags) }
            .unwrap();
        flags & QUOTA_LIMITS_HARDWS_MAX_ENABLE.0 != 0
    }

    /// Waits until `actual` gives `expected`.
    #[track_caller]
    pub fn soon<T: PartialEq + std::fmt::Debug>(actual: impl Fn() -> T, expected: T) {
        let started = Instant::now();
        while actual() != expected && started.elapsed() < SOON {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(actual(), expected);
    }

    /// The file name of this program and so of every `Helper`.
    fn own_name() -> String {
        let path = env::current_exe().unwrap();
        path.file_name().unwrap().to_str().unwrap().to_string()
    }

    /// Marks a click among what `Helper::input` gives.
    pub const INPUTS_OF_CLICKS: isize = 1 << 40;

    /// Keeps a maximized window as small as the others, and notes its input.
    unsafe extern "system" fn small_window(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_GETMINMAXINFO {
            let limits = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            limits.ptMaxPosition = POINT { x: 0, y: 0 };
            limits.ptMaxSize = POINT { x: 260, y: 90 };
            return LRESULT(0);
        }
        let noted = || unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) };
        let note = |input| unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, input) };
        match message {
            WM_KEYDOWN => _ = note((noted() & 0xffff) << 8 | wparam.0 as isize),
            WM_LBUTTONDOWN => _ = note(INPUTS_OF_CLICKS | lparam.0),
            WM_APP => return LRESULT(note(0)),
            _ => {}
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// Refuses the focus for every window of this thread.
    unsafe extern "system" fn refuse_focus(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HCBT_ACTIVATE as i32 {
            return LRESULT(1);
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// A hidden one in the corner of the screen.
    fn create_window(title: PCWSTR) -> HWND {
        let procedure = small_window as *const () as isize;
        unsafe {
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("STATIC"),
                title,
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                240,
                80,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            SetWindowLongPtrW(window, GWLP_WNDPROC, procedure);
            window
        }
    }

    #[test]
    fn a_window_is_as_large_as_its_area() {
        let area = RECT {
            left: -900,
            top: 40,
            right: -84,
            bottom: 678,
        };
        let size = window_size_of(area).unwrap();
        assert_eq!((size.width, size.height), (816, 638));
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
        let ballast = vec![1u8; BALLAST as usize];
        if mode != "focusable" {
            let thread = unsafe { GetCurrentThreadId() };
            unsafe { SetWindowsHookExW(WH_CBT, Some(refuse_focus), None, thread) }.unwrap();
        }
        let main = create_window(w!("Tandem test"));
        create_window(w!("Tandem test helper window"));
        create_window(w!(""));
        if mode == "colored" {
            let color = unsafe { CreateSolidBrush(COLORREF(0x001e_14c8)) };
            unsafe { SetClassLongPtrW(main, GCLP_HBRBACKGROUND, color.0 as isize) };
        }
        let shown = match mode.as_str() {
            "maximized" => SW_MAXIMIZE,
            "windowless" => SW_HIDE,
            _ => SW_SHOWNA,
        };
        let _ = unsafe { ShowWindow(main, shown) };
        if mode == "on top" {
            let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            unsafe { SetWindowPos(main, Some(HWND_TOPMOST), 0, 0, 0, 0, how) }.unwrap();
        }
        // Not `println!`, whose output the test runner holds back.
        writeln!(std::io::stdout(), "ready").unwrap();

        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
            unsafe { DispatchMessageW(&message) };
        }
        drop(ballast);
    }

    #[test]
    fn hiding_minimizes_and_takes_off_the_taskbar() {
        let helper = Helper::start("normal");
        let client = helper.client();
        soon(|| helper.main(), SHOWN);
        let other = Helper::start("normal");
        let visible = || with_visible_window(&[other.pid(), helper.pid()]);
        let mut both = [other.pid(), helper.pid()];
        both.sort_unstable();
        assert_eq!(visible(), both);

        client.hide();

        soon(|| helper.main(), HIDDEN);
        assert_eq!(visible(), [other.pid()]);
        assert_eq!(slowed(&client), (true, true));

        client.bring_back();

        soon(|| helper.main(), SHOWN);
        assert_eq!(visible(), both);
        assert_eq!(slowed(&client), (false, false));
    }

    #[test]
    fn putting_back_leaves_it_minimized_on_the_taskbar() {
        let helper = Helper::start("normal");
        let client = helper.client();
        let on_the_taskbar = State {
            visible: true,
            ..HIDDEN
        };
        client.hide();
        soon(|| helper.main(), HIDDEN);

        client.put_back();

        soon(|| helper.main(), on_the_taskbar);
        assert_eq!(slowed(&client), (false, false));
        assert_eq!(state(helper.window(TITLED_HELPER)), NEVER_SHOWN);

        // Also without giving the window time to hide first.
        client.bring_back();
        soon(|| helper.main(), SHOWN);
        client.hide();
        client.put_back();
        thread::sleep(SETTLED);
        soon(|| helper.main(), on_the_taskbar);
    }

    #[test]
    fn a_hidden_window_keeps_its_size() {
        let helper = Helper::start("normal");
        let client = helper.client();
        soon(|| helper.main(), SHOWN);
        let normal = RECT {
            right: 240,
            bottom: 80,
            ..RECT::default()
        };
        let area = Some(WindowArea::Exact(normal));
        assert_eq!(client.window_area(), area);

        client.hide();
        soon(|| helper.main(), HIDDEN);
        assert_eq!(client.window_area(), area);

        client.put_back();
        soon(|| helper.main().visible, true);
        assert_eq!(client.window_area(), area);
        assert_eq!(Helper::start("windowless").client().window_area(), None);

        let maximized = Helper::start("maximized");
        let client = maximized.client();
        soon(|| maximized.main().maximized, true);
        let large = RECT {
            right: 260,
            bottom: 90,
            ..RECT::default()
        };
        assert_eq!(client.window_area(), Some(WindowArea::Exact(large)));
        client.hide();
        soon(|| maximized.main(), HIDDEN);
        assert_eq!(client.window_area(), Some(WindowArea::Maximized(normal)));
    }

    #[test]
    fn showing_brings_back_a_maximized_window() {
        let helper = Helper::start("maximized");
        let client = helper.client();
        let maximized = State {
            maximized: true,
            ..SHOWN
        };
        soon(|| helper.main(), maximized);

        client.hide();
        soon(|| helper.main(), HIDDEN);
        client.bring_back();

        soon(|| helper.main(), maximized);
    }

    #[test]
    fn a_shown_window_stays_maximized() {
        let helper = Helper::start("maximized");
        let client = helper.client();
        let maximized = State {
            maximized: true,
            ..SHOWN
        };
        soon(|| helper.main(), maximized);

        client.bring_back();

        thread::sleep(SETTLED);
        assert_eq!(helper.main(), maximized);
    }

    #[test]
    #[ignore = "takes the focus, and Windows may refuse that while somebody types"]
    fn showing_brings_the_window_to_the_front() {
        let before = unsafe { GetForegroundWindow() };
        let helper = Helper::start("focusable");
        let client = helper.client();
        client.hide();
        soon(|| helper.main(), HIDDEN);
        assert_ne!(unsafe { GetForegroundWindow() }, helper.window(MAIN));

        client.show();

        soon(|| helper.main(), SHOWN);
        soon(|| unsafe { GetForegroundWindow() }, helper.window(MAIN));
        let _ = unsafe { SetForegroundWindow(before) };
    }

    #[test]
    fn a_helper_window_stays_hidden() {
        let helper = Helper::start("normal");
        let client = helper.client();
        let others = || {
            let mut windows = windows_of(helper.pid());
            windows.retain(|&window| window != helper.window(MAIN));
            windows
        };
        // One with a title and one without, and maybe some of Windows itself.
        assert!(others().contains(&helper.window(TITLED_HELPER)));
        assert!(others().contains(&helper.window("")));
        let unchanged = || {
            others()
                .into_iter()
                .all(|window| state(window) == NEVER_SHOWN)
        };
        assert!(unchanged());

        client.hide();
        soon(|| helper.main(), HIDDEN);
        thread::sleep(SETTLED);
        assert!(unchanged());

        client.bring_back();
        soon(|| helper.main(), SHOWN);
        thread::sleep(SETTLED);
        assert!(unchanged());
    }

    #[test]
    fn another_program_is_never_touched() {
        let helper = Helper::start("normal");
        let other = Helper::start("normal");

        // Not Roblox, and so what a reused process id would lead to.
        assert!(Client::open(other.pid()).is_none());
        assert!(Client::open_program(other.pid(), "Other.exe").is_none());

        let client = helper.client();
        client.hide();
        client.trim(0);
        soon(|| helper.main(), HIDDEN);
        thread::sleep(SETTLED);

        let untouched = other.client();
        assert_eq!(other.main(), SHOWN);
        assert_eq!(slowed(&untouched), (false, false));
        // Can also fail if Windows itself frees memory because RAM is short.
        assert!(untouched.in_ram().unwrap() > BALLAST);
    }

    #[test]
    fn a_program_that_ended_is_gone() {
        let mut helper = Helper::start("normal");
        let client = helper.client();
        helper.0.kill().unwrap();
        helper.0.wait().unwrap();

        // `client` still holds its handle, so this process id isn't reused.
        assert!(Client::open_program(helper.pid(), &own_name()).is_none());
        client.hide();
        client.trim(0);
        client.bring_back();
        assert!(with_visible_window(&[helper.pid()]).is_empty());
    }

    #[test]
    fn trimming_keeps_small_clients_alone() {
        let helper = Helper::start("normal");
        let client = helper.client();
        // This and the next check can also fail if Windows itself frees memory
        // because RAM is short.
        assert!(client.in_ram().unwrap() > BALLAST);

        client.trim(10 * BALLAST);
        thread::sleep(SETTLED);
        assert!(client.in_ram().unwrap() > BALLAST);

        client.trim(BALLAST / 2);
        soon(|| client.in_ram().unwrap() < BALLAST / 2, true);
    }

    #[test]
    fn a_limited_client_stays_below_it_until_it_is_shown() {
        let helper = Helper::start("normal");
        let client = helper.client();
        client.hide();

        client.limit_ram(Some(BALLAST / 2));

        soon(|| client.in_ram().unwrap() <= BALLAST / 2, true);
        assert!(is_limited(&client));

        client.bring_back();
        assert!(!is_limited(&client));
    }

    #[test]
    fn a_minimized_window_changes_its_height_and_stays_minimized() {
        let helper = Helper::start("normal");
        let client = helper.client();
        soon(|| helper.main(), SHOWN);
        let height = || match client.window_area() {
            Some(WindowArea::Exact(area)) => area.bottom - area.top,
            other => panic!("{other:?}"),
        };
        let mut drawing = Drawing::default();
        drawing.keep(&[helper.pid()]);
        assert_eq!(height(), 80);

        client.hide();
        soon(|| helper.main(), HIDDEN);
        drawing.keep(&[helper.pid()]);

        soon(height, 81);
        thread::sleep(SETTLED);
        assert_eq!(helper.main(), HIDDEN);
        drawing.keep(&[helper.pid()]);
        thread::sleep(SETTLED);
        assert_eq!(height(), 81);

        client.bring_back();
        soon(|| helper.main(), SHOWN);
        // It has it back a moment after it isn't minimized anymore.
        soon(height, 81);

        // And on the taskbar.
        drawing.keep(&[helper.pid()]);
        minimize(&[helper.window(MAIN)]);
        let on_the_taskbar = State {
            visible: true,
            ..HIDDEN
        };
        soon(|| helper.main(), on_the_taskbar);
        drawing.keep(&[helper.pid()]);
        soon(height, 80);
        thread::sleep(SETTLED);
        assert_eq!(helper.main(), on_the_taskbar);
    }

    #[test]
    fn a_maximized_window_that_was_hidden_comes_back_with_another_size() {
        let helper = Helper::start("maximized");
        let client = helper.client();
        soon(|| helper.main().maximized, true);
        let mut drawing = Drawing::default();
        drawing.keep(&[helper.pid()]);

        client.hide();
        soon(|| helper.main(), HIDDEN);
        drawing.keep(&[helper.pid()]);
        thread::sleep(SETTLED);
        assert_eq!(helper.main(), HIDDEN);

        client.bring_back();
        soon(|| helper.main(), SHOWN);
    }

    #[test]
    fn hiding_twice_and_showing_once_is_shown() {
        let helper = Helper::start("normal");
        let client = helper.client();

        client.hide();
        soon(|| helper.main(), HIDDEN);
        client.hide();
        thread::sleep(SETTLED);
        assert_eq!(helper.main(), HIDDEN);
        client.bring_back();
        soon(|| helper.main(), SHOWN);

        // Also without giving the window time in between.
        client.hide();
        client.hide();
        client.bring_back();
        thread::sleep(SETTLED);
        soon(|| helper.main(), SHOWN);
        assert_eq!(slowed(&client), (false, false));

        client.hide();
        client.bring_back();
        client.hide();
        thread::sleep(SETTLED);
        soon(|| helper.main(), HIDDEN);
    }

    /// This program under another name, so that the helpers of other tests
    /// aren't leftovers.
    fn copy_as(dir: &Path, name: &str) -> PathBuf {
        let program = dir.join(name);
        fs::copy(env::current_exe().unwrap(), &program).unwrap();
        program
    }

    #[test]
    fn leftovers_with_an_open_window_get_full_power_back() {
        let dir = tempfile::tempdir().unwrap();
        let name = "tandem-test-slowed.exe";
        let helper = Helper::start_from(&copy_as(dir.path(), name), "normal");
        let client = Client::open_program(helper.pid(), name).unwrap();
        // As if it opened its window after `hide`.
        client.set_priority(IDLE_PRIORITY_CLASS);
        client.set_efficiency_mode(true);
        assert_eq!(slowed(&client), (true, true));

        show_leftovers_of(name);

        assert_eq!(slowed(&client), (false, false));
        thread::sleep(SETTLED);
        assert_eq!(helper.main(), SHOWN);
    }

    #[test]
    fn leftovers_are_back_on_the_taskbar() {
        let dir = tempfile::tempdir().unwrap();
        let name = "tandem-test-leftover.exe";
        let program = copy_as(dir.path(), name);
        let helper = Helper::start_from(&program, "normal");
        let open = Helper::start_from(&program, "normal");
        // Dropped right away, as after a crash.
        Client::open_program(helper.pid(), name).unwrap().hide();
        soon(|| helper.main(), HIDDEN);

        show_leftovers_of(name);

        let on_the_taskbar = State {
            visible: true,
            ..HIDDEN
        };
        soon(|| helper.main(), on_the_taskbar);
        let client = Client::open_program(helper.pid(), name).unwrap();
        assert_eq!(slowed(&client), (false, false));
        assert_eq!(state(helper.window(TITLED_HELPER)), NEVER_SHOWN);
        thread::sleep(SETTLED);
        assert_eq!(open.main(), SHOWN);
    }
}
