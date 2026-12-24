//! Measures what programs use of the computer: CPU, memory and GPU.
//!
//! Knows process ids, not accounts. It only asks Windows and never looks inside
//! a program.

use std::collections::HashMap;
use std::mem;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetProcessTimes, PROCESS_ACCESS_RIGHTS,
};
use windows::core::{Owned, PCWSTR, w};

use crate::processes::{Process, ROBLOX};

/// Nothing is measured more often.
const EVERY: Duration = Duration::from_secs(1);
/// Who asks once per second can come so much too early. Then the answer waits for
/// the second to be over, instead of being the last one again.
const TOO_EARLY: Duration = Duration::from_millis(100);
/// CPU and GPU are averages between two looks. How long after the first one the
/// second one comes if there was none before.
const SECOND_LOOK_AFTER: Duration = Duration::from_millis(250);
/// How long after the last question everything is closed and forgotten.
const CLOSE_AFTER: Duration = Duration::from_secs(10);

const GPU_ENGINES: PCWSTR = w!(r"\GPU Engine(*)\Utilization Percentage");
const GPU_MEMORY: PCWSTR = w!(r"\GPU Process Memory(*)\Dedicated Usage");

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// Those of the clients that are open, in the order of the question.
    pub clients: Vec<ClientUse>,
    /// How many bytes programs can still reserve on this computer.
    pub free: u64,
}

/// CPU and GPU in percent of the whole computer since the last reading, or for a
/// moment if there was none. The rest in bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientUse {
    pub pid: u32,
    pub cpu: f64,
    pub ram: u64,
    pub reserved: u64,
    /// Of the graphics card it uses most. None if Windows doesn't know.
    pub gpu: Option<f64>,
    /// None if Windows doesn't know.
    pub vram: Option<u64>,
}

/// Measures on a thread of its own, because Windows can take a while. The thread
/// sleeps while nobody asks.
pub struct Meter {
    questions: mpsc::Sender<Question>,
}

struct Question {
    /// Not when its turn comes: the first reading can take a while, and also
    /// answers what was asked meanwhile.
    asked_at: Instant,
    pids: Vec<u32>,
    answer: oneshot::Sender<Option<Reading>>,
}

impl Meter {
    /// Only measures Roblox clients.
    pub fn start() -> Meter {
        Meter::of_program(ROBLOX)
    }

    fn of_program(name: &'static str) -> Meter {
        let (questions, receiver) = mpsc::channel();
        thread::spawn(move || answer(&receiver, name));
        Meter { questions }
    }

    /// What these clients use. A second question within a second gets the same
    /// answer, also if it is about others. None if Windows can't tell.
    pub async fn read(&self, pids: Vec<u32>) -> Option<Reading> {
        let (answer, reading) = oneshot::channel();
        let question = Question {
            asked_at: Instant::now(),
            pids,
            answer,
        };
        self.questions.send(question).ok()?;
        reading.await.ok()?
    }
}

fn answer(questions: &Receiver<Question>, program: &'static str) {
    while let Ok(mut question) = questions.recv() {
        let mut gauge = Gauge::new(program);
        let mut paced = Paced::default();
        loop {
            let reading = paced.read(question.asked_at, &RealClock, || {
                gauge.measure(&question.pids)
            });
            // Fails only if nobody waits for it anymore.
            let _ = question.answer.send(reading);
            match questions.recv_timeout(CLOSE_AFTER) {
                Ok(next) => question = next,
                Err(_) => break,
            }
        }
    }
}

/// So that tests don't depend on the time.
trait Clock {
    fn now(&self) -> Instant;
    fn sleep(&self, time: Duration);
}

struct RealClock;

impl Clock for RealClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, time: Duration) {
        thread::sleep(time);
    }
}

/// Repeats the last reading until it is time for a new one.
struct Paced<T> {
    /// With the time at which measuring it started.
    last: Option<(Instant, T)>,
}

impl<T> Default for Paced<T> {
    fn default() -> Paced<T> {
        Paced { last: None }
    }
}

impl<T: Clone> Paced<T> {
    fn read(&mut self, asked_at: Instant, clock: &impl Clock, measure: impl FnOnce() -> T) -> T {
        if let Some((started_at, reading)) = &self.last {
            let left =
                |at: Instant| EVERY.saturating_sub(at.saturating_duration_since(*started_at));
            if left(asked_at) > TOO_EARLY {
                return reading.clone();
            }
            // Often over by now, if the question had to wait for its turn.
            clock.sleep(left(clock.now()));
        }
        let started_at = clock.now();
        let reading = measure();
        self.last = Some((started_at, reading.clone()));
        reading
    }
}

/// How much CPU time a process has used until a moment.
#[derive(Clone, Copy)]
struct CpuTime {
    /// Tells it from an earlier process with the same id.
    created: u64,
    used: Duration,
    at: Instant,
}

impl CpuTime {
    fn of(process: &Process) -> Option<CpuTime> {
        let mut created = FILETIME::default();
        let mut ended = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: the handle has the right to query, and the times outlive the
        // call.
        unsafe {
            GetProcessTimes(
                process.handle(),
                &mut created,
                &mut ended,
                &mut kernel,
                &mut user,
            )
        }
        .ok()?;
        Some(CpuTime {
            created: steps(created),
            used: Duration::from_nanos(100 * (steps(kernel) + steps(user))),
            at: Instant::now(),
        })
    }

    /// In percent of the whole computer. None if it was another process then, or
    /// if that is so long ago that the computer must have slept.
    fn percent_since(&self, before: &CpuTime, processors: u32) -> Option<f64> {
        let passed = self.at.duration_since(before.at);
        if self.created != before.created || passed.is_zero() || passed > CLOSE_AFTER {
            return None;
        }
        let used = self.used.saturating_sub(before.used);
        let share = used.as_secs_f64() / (passed.as_secs_f64() * f64::from(processors));
        Some((100.0 * share).min(100.0))
    }
}

/// A time in the steps of 100 ns that Windows counts in.
fn steps(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

struct Gauge {
    /// The file name a program must have to be measured.
    program: &'static str,
    /// None if Windows can't open them.
    gpu: Option<GpuCounters>,
    /// From the last look, by process id.
    cpu_times: HashMap<u32, CpuTime>,
}

struct Look {
    clients: Vec<ClientUse>,
    /// False if something can only be told after another look.
    is_complete: bool,
}

impl Gauge {
    fn new(program: &'static str) -> Gauge {
        Gauge {
            program,
            gpu: None,
            cpu_times: HashMap::new(),
        }
    }

    fn measure(&mut self, pids: &[u32]) -> Option<Reading> {
        let free = free_to_reserve()?;
        if pids.is_empty() {
            *self = Gauge::new(self.program);
            let clients = Vec::new();
            return Some(Reading { clients, free });
        }
        let mut look = self.look(pids);
        if !look.is_complete {
            thread::sleep(SECOND_LOOK_AFTER);
            look = self.look(pids);
        }
        Some(Reading {
            clients: look.clients,
            free,
        })
    }

    /// Compares with the last look. Leaves out clients that weren't there then.
    fn look(&mut self, pids: &[u32]) -> Look {
        if self.gpu.is_none() {
            self.gpu = GpuCounters::open();
        }
        let gpu = self.gpu.as_ref().map(GpuCounters::read);
        let gpu = gpu.unwrap_or_default();
        let processors = processors();
        let before = mem::take(&mut self.cpu_times);
        let mut look = Look {
            clients: Vec::new(),
            is_complete: true,
        };
        for &pid in pids {
            let Some(process) = Process::open(pid, self.program, PROCESS_ACCESS_RIGHTS(0)) else {
                continue;
            };
            let (time, memory) = (CpuTime::of(&process), process.memory());
            let private = process.private_in_ram();
            // Asked last, because one that ended uses nothing anymore.
            let (Some(time), Some(memory), true) = (time, memory, process.is_running()) else {
                continue;
            };
            self.cpu_times.insert(pid, time);
            let before = before.get(&pid);
            let cpu = before.and_then(|before| time.percent_since(before, processors));
            let busy = gpu.engines.as_ref().map(|engines| busiest(engines, pid));
            look.is_complete &= cpu.is_some() && busy != Some(None);
            if let Some(cpu) = cpu {
                look.clients.push(ClientUse {
                    pid,
                    cpu,
                    // Without what it shares, like Task Manager. Older versions
                    // of Windows don't tell that.
                    ram: private.unwrap_or(memory.WorkingSetSize as u64),
                    reserved: memory.PagefileUsage as u64,
                    gpu: busy.flatten(),
                    vram: gpu.memory.as_ref().and_then(|memory| sum(memory, pid)),
                });
            }
        }
        look
    }
}

/// Counters of Windows for all programs that use a graphics card.
struct GpuCounters {
    query: Owned<PDH_HQUERY>,
    engines: Option<PDH_HCOUNTER>,
    memory: Option<PDH_HCOUNTER>,
}

impl GpuCounters {
    fn open() -> Option<GpuCounters> {
        GpuCounters::open_with(GPU_ENGINES)
    }

    fn open_with(engines: PCWSTR) -> Option<GpuCounters> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` outlives the call, and only the `Owned` closes it.
        let query = unsafe {
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            Owned::new(query)
        };
        let add = |name| {
            let mut counter = PDH_HCOUNTER::default();
            // The English names work in every language of Windows.
            // SAFETY: the query is open, and `counter` outlives the call.
            let result = unsafe { PdhAddEnglishCounterW(*query, name, 0, &mut counter) };
            (result == 0).then_some(counter)
        };
        let (engines, memory) = (add(engines), add(GPU_MEMORY));
        Some(GpuCounters {
            query,
            engines,
            memory,
        })
    }

    /// The engines need an earlier call to compare with.
    fn read(&self) -> GpuUse {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(*self.query) } != 0 {
            return GpuUse::default();
        }
        // SAFETY: the counters belong to the open query.
        unsafe {
            GpuUse {
                engines: self.engines.and_then(|engines| instances(engines)),
                memory: self.memory.and_then(|memory| instances(memory)),
            }
        }
    }
}

/// What the counters say about all programs. None where Windows doesn't know.
#[derive(Default)]
struct GpuUse {
    /// How busy each keeps the graphics card, in percent.
    engines: Option<Instances>,
    /// Bytes in the memory of the graphics card.
    memory: Option<Instances>,
}

/// The value of each program and graphics card with the program's process id.
/// None if it is too new to have one.
type Instances = Vec<(u32, Option<f64>)>;

/// # Safety
/// The counter has to belong to an open query.
unsafe fn instances(counter: PDH_HCOUNTER) -> Option<Instances> {
    let (mut bytes, mut count) = (0, 0);
    // SAFETY: the counter is valid, and the numbers outlive the call.
    let result = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
    };
    match result {
        0 => return Some(Vec::new()),
        PDH_MORE_DATA => {}
        _ => return None,
    }
    // The names are behind the items, so this is more than `count`.
    let length = (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
    let mut items = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); length];
    // SAFETY: as above, and `items` has at least the size in `bytes`.
    let result = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut bytes,
            &mut count,
            Some(items.as_mut_ptr()),
        )
    };
    if result != 0 {
        return None;
    }
    let found = items[..count as usize].iter().filter_map(|item| {
        // SAFETY: Windows wrote the name into `items`, and the value in the
        // format it was asked for.
        let (name, value) =
            unsafe { (item.szName.to_string(), item.FmtValue.Anonymous.doubleValue) };
        let is_valid = matches!(
            item.FmtValue.CStatus,
            PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
        );
        Some((pid_in(&name.ok()?)?, is_valid.then_some(value)))
    });
    Some(found.collect())
}

/// How busy it keeps the graphics card it uses most. None if it is too new.
fn busiest(engines: &Instances, pid: u32) -> Option<f64> {
    let mut own = engines.iter().filter(|(owner, _)| *owner == pid).peekable();
    if own.peek().is_none() {
        // It uses none, because Windows lists all that do.
        return Some(0.0);
    }
    own.filter_map(|&(_, busy)| busy).reduce(f64::max)
}

/// The bytes it has on all graphics cards together. None if Windows can't tell.
fn sum(memory: &Instances, pid: u32) -> Option<u64> {
    let mut own = memory.iter().filter(|(owner, _)| *owner == pid).peekable();
    if own.peek().is_none() {
        return Some(0);
    }
    let bytes = own.filter_map(|&(_, bytes)| bytes).reduce(|a, b| a + b)?;
    Some(bytes as u64)
}

/// How many this computer has.
fn processors() -> u32 {
    // SAFETY: it only returns a number, 0 if it fails.
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

/// The process id in a name like `pid_1234_luid_0x00000000_0x0000EC52_phys_0`.
fn pid_in(instance: &str) -> Option<u32> {
    let (pid, _) = instance.strip_prefix("pid_")?.split_once('_')?;
    pid.parse().ok()
}

/// How many bytes programs can still reserve on this computer.
fn free_to_reserve() -> Option<u64> {
    let mut computer = PERFORMANCE_INFORMATION::default();
    let size = size_of_val(&computer) as u32;
    // SAFETY: `computer` has the given size and outlives the call.
    unsafe { K32GetPerformanceInfo(&mut computer, size) }
        .as_bool()
        .then(|| {
            let pages = computer.CommitLimit.saturating_sub(computer.CommitTotal);
            (pages * computer.PageSize) as u64
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::env;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, Command, Stdio};

    const HELPER: &str = "TANDEM_TEST_METER";
    const MB: u64 = 1024 * 1024;
    /// How much a helper has in RAM, besides the little every program needs.
    const BALLAST: u64 = 200 * MB;

    /// This test program, started again with only `helper` to run.
    struct Helper(Child);

    impl Helper {
        /// `small` ones have no ballast and do nothing, the others keep one
        /// processor busy.
        fn start(mode: &str) -> Helper {
            let mut child = Command::new(env::current_exe().unwrap())
                .args(["--exact", "meter::tests::helper", "--ignored"])
                .env(HELPER, mode)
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

        fn end(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Drop for Helper {
        fn drop(&mut self) {
            self.end();
        }
    }

    #[test]
    #[ignore = "not a test, other tests start it as a program"]
    fn helper() {
        let Ok(mode) = env::var(HELPER) else {
            return;
        };
        thread::spawn(|| {
            thread::sleep(Duration::from_secs(60));
            std::process::exit(1);
        });
        let busy = mode != "small";
        let ballast = vec![1u8; if busy { BALLAST as usize } else { 0 }];
        // Not `println!`, whose output the test runner holds back.
        writeln!(std::io::stdout(), "ready").unwrap();
        if !busy {
            thread::sleep(Duration::from_secs(60));
        }
        loop {
            std::hint::black_box(&ballast);
        }
    }

    /// Measures the helpers instead of Roblox.
    fn gauge() -> Gauge {
        Gauge::new(own_name())
    }

    /// The file name of this program and so of every `Helper`.
    fn own_name() -> &'static str {
        let path = env::current_exe().unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        name.to_string().leak()
    }

    fn pids(reading: &Reading) -> Vec<u32> {
        reading.clients.iter().map(|client| client.pid).collect()
    }

    #[test]
    fn cpu_is_part_of_the_whole_computer() {
        let at = Instant::now();
        let time = |created, used, seconds| CpuTime {
            created,
            used: Duration::from_secs(used),
            at: at + Duration::from_secs(seconds),
        };
        let before = time(7, 100, 0);

        // Two of 16 processors, for 4 seconds.
        assert_eq!(time(7, 108, 4).percent_since(&before, 16), Some(12.5));
        assert_eq!(time(7, 164, 4).percent_since(&before, 16), Some(100.0));
        // Windows counts in steps, so it can be a little too much.
        assert_eq!(time(7, 165, 4).percent_since(&before, 16), Some(100.0));
        assert_eq!(time(7, 100, 4).percent_since(&before, 16), Some(0.0));
        // Another process with the same id.
        assert_eq!(time(8, 108, 4).percent_since(&before, 16), None);
        assert_eq!(time(7, 100, 0).percent_since(&before, 16), None);
        // The computer slept in between.
        assert_eq!(time(7, 108, 3600).percent_since(&before, 16), None);
    }

    /// Only goes on when it is told to.
    struct FakeClock(Cell<Instant>);

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            self.0.get()
        }

        fn sleep(&self, time: Duration) {
            self.0.set(self.now() + time);
        }
    }

    #[test]
    fn two_questions_within_a_second_measure_once() {
        let began = Instant::now();
        let clock = FakeClock(Cell::new(began));
        let mut paced = Paced::default();
        let mut measured = 0;
        let mut ask = |after| {
            let asked_at = began + Duration::from_millis(after);
            clock.0.set(asked_at);
            paced.read(asked_at, &clock, || {
                measured += 1;
                measured
            })
        };

        assert_eq!(ask(0), 1);
        assert_eq!(ask(0), 1);
        assert_eq!(ask(800), 1);
        // A little early, so it waits, and then counts as asked after 1000.
        assert_eq!(ask(990), 2);
        assert_eq!(ask(1800), 2);
        assert_eq!(ask(2000), 3);
        assert_eq!(ask(7000), 4);
    }

    #[test]
    fn a_slow_reading_brings_the_next_ones_no_closer() {
        let began = Instant::now();
        let clock = FakeClock(Cell::new(began));
        let mut paced = Paced::default();
        let mut starts = Vec::new();
        // When it was asked, and how long measuring would take, in milliseconds.
        for (asked, takes) in [(0, 2000), (1100, 3), (2150, 3), (2950, 3)] {
            let asked_at = began + Duration::from_millis(asked);
            // Its turn comes once the one before is answered.
            clock.0.set(clock.now().max(asked_at));
            paced.read(asked_at, &clock, || {
                starts.push(clock.now().duration_since(began).as_millis());
                clock.sleep(Duration::from_millis(takes));
            });
        }
        assert_eq!(starts, [0, 2000, 3000]);
    }

    #[test]
    fn a_name_has_the_process_id() {
        let engine = "pid_23724_luid_0x00000000_0x0000EC52_phys_0_eng_0_engtype_3D";
        assert_eq!(pid_in(engine), Some(23724));
        assert_eq!(pid_in("pid_4_luid_0x00000000_0x0000EC52_phys_0"), Some(4));
        assert_eq!(pid_in("_Total"), None);
        assert_eq!(pid_in("pid_"), None);
    }

    #[test]
    fn every_part_of_a_graphics_card_counts() {
        // Which part Roblox draws with depends on the graphics card and on how it
        // draws. With Vulkan it may be another one than "3D".
        let read = |name| {
            let counters = GpuCounters::open_with(name).unwrap();
            // Windows has nothing to tell before the second look.
            counters.read();
            thread::sleep(Duration::from_millis(100));
            counters.read().engines.unwrap_or_default().len()
        };
        let only_3d = read(w!(r"\GPU Engine(*engtype_3D)\Utilization Percentage"));
        // A computer without a graphics card has none.
        assert!(only_3d == 0 || read(GPU_ENGINES) > 2 * only_3d);
    }

    #[test]
    fn the_busiest_graphics_card_counts() {
        let engines = vec![
            (1, Some(2.5)),
            (2, Some(90.0)),
            (1, Some(30.0)),
            (1, None),
            (3, None),
        ];
        assert_eq!(busiest(&engines, 1), Some(30.0));
        assert_eq!(busiest(&engines, 3), None);
        // Windows knows all that use one, so this one doesn't.
        assert_eq!(busiest(&engines, 4), Some(0.0));
    }

    #[test]
    fn the_memory_on_all_graphics_cards_counts() {
        let memory = vec![
            (1, Some(300.0)),
            (2, Some(7.0)),
            (1, Some(20.0)),
            (1, None),
            (3, None),
        ];
        assert_eq!(sum(&memory, 1), Some(320));
        assert_eq!(sum(&memory, 3), None);
        assert_eq!(sum(&memory, 4), Some(0));
    }

    /// Fails if Windows takes memory away from the helper because RAM is short.
    #[test]
    fn a_real_program_is_measured() {
        let helper = Helper::start("busy");
        let mut gauge = gauge();

        let reading = gauge.measure(&[helper.pid()]).unwrap();

        let [client] = &reading.clients[..] else {
            panic!("{reading:?}");
        };
        assert_eq!(client.pid, helper.pid());
        let share = client.ram as f64 / BALLAST as f64;
        assert!((0.8..1.2).contains(&share), "{client:?}");
        // The rest is shared with other programs, like parts of Windows.
        let process = Process::open(client.pid, own_name(), PROCESS_ACCESS_RIGHTS(0)).unwrap();
        let in_ram = process.memory().unwrap().WorkingSetSize as u64;
        assert!(client.ram < in_ram, "{client:?} {in_ram}");
        assert!(client.reserved >= BALLAST, "{client:?}");
        // One thread is busy, or less if others are too. It can seem to be more,
        // because Windows counts in steps of 16 ms and this test may be held up.
        let one = 100.0 / f64::from(processors());
        assert!((0.0..=3.0 * one).contains(&client.cpu), "{client:?}");
        // It draws nothing. None on a computer without these counters.
        assert_eq!(client.gpu.unwrap_or(0.0), 0.0);
        assert_eq!(client.vram.unwrap_or(0), 0);
        assert!(reading.free > 0);

        // Others can keep it from running, but not for so long.
        let began = Instant::now();
        let mut cpu = client.cpu;
        while cpu < one / 4.0 && began.elapsed() < Duration::from_secs(20) {
            thread::sleep(SECOND_LOOK_AFTER);
            cpu = gauge.measure(&[helper.pid()]).unwrap().clients[0].cpu;
        }
        assert!(cpu >= one / 4.0, "{cpu} of {one}");
    }

    #[test]
    fn a_client_that_ended_is_left_out() {
        let mut first = Helper::start("small");
        let second = Helper::start("small");
        let both = [first.pid(), second.pid()];
        let mut gauge = gauge();
        assert_eq!(pids(&gauge.measure(&both).unwrap()), both);

        // `first` still has its handle, so this process id isn't reused.
        first.end();

        assert_eq!(pids(&gauge.measure(&both).unwrap()), [second.pid()]);
        assert_eq!(gauge.cpu_times.len(), 1);
    }

    #[test]
    fn another_program_is_never_measured() {
        let helper = Helper::start("small");
        // What a reused process id would lead to.
        let mut roblox = Gauge::new(ROBLOX);
        assert!(roblox.measure(&[helper.pid()]).unwrap().clients.is_empty());
    }

    #[test]
    fn without_clients_nothing_stays_open() {
        let helper = Helper::start("small");
        let mut gauge = gauge();
        gauge.measure(&[helper.pid()]).unwrap();

        let reading = gauge.measure(&[]).unwrap();

        assert!(reading.clients.is_empty() && reading.free > 0);
        assert!(gauge.gpu.is_none() && gauge.cpu_times.is_empty());
    }

    #[tokio::test]
    async fn two_questions_at_once_get_the_same_answer() {
        let helper = Helper::start("small");
        let meter = Meter::of_program(own_name());

        let ask = || meter.read(vec![helper.pid()]);
        let (first, second) = tokio::join!(ask(), ask());

        let first = first.unwrap();
        assert_eq!(pids(&first), [helper.pid()]);
        assert_eq!(second, Some(first));
    }

    /// `cargo test what_a_reading_costs -- --ignored --nocapture`
    #[test]
    #[ignore = "only prints how long it takes"]
    fn what_a_reading_costs() {
        let helpers: Vec<Helper> = (0..50).map(|_| Helper::start("small")).collect();
        let all: Vec<u32> = helpers.iter().map(Helper::pid).collect();
        for count in [0, 1, 50] {
            let mut gauge = gauge();
            let mut times: Vec<Duration> = (0..21)
                .map(|_| {
                    thread::sleep(Duration::from_millis(100));
                    let began = Instant::now();
                    let reading = gauge.measure(&all[..count]).unwrap();
                    assert_eq!(reading.clients.len(), count);
                    began.elapsed()
                })
                .collect();
            let first = times.remove(0);
            times.sort_unstable();
            println!(
                "{count} processes: first {first:?}, then {:?}, at most {:?}",
                times[times.len() / 2],
                times[times.len() - 1]
            );
        }
    }
}
