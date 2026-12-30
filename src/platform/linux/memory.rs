//! Keeps what hidden clients have in RAM near a limit, with the groups of processes of
//! Linux (cgroups). Flatpak opens every app in a group of its own, and `in_own_group`
//! does that for others.
//!
//! Linux could keep a limit by itself (`memory.high`). But whoever needs more then has
//! to wait up to two seconds again and again, and Roblox would lose its connection. So
//! the launcher only asks Linux from time to time to move what a client uses least to
//! the swap. Nothing of that stays when the launcher ends.

use std::collections::HashSet;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, MutexGuard, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use super::flatpak::find_program;
use super::tree::Process;
use super::{folders, meter, tree};
use crate::platform::starting::ALLOCATOR;

const GROUPS: &str = "/sys/fs/cgroup";
const RECLAIM: &str = "memory.reclaim";
/// So much is moved at once. After each part it looks whether that is still wanted.
const PART: u64 = 32 * 1024 * 1024;
const LOOK_EVERY: Duration = Duration::from_secs(5);
/// One that needs more than its limit gets it back. The more often that happens, the
/// longer it is left alone, or it would only be busy with that.
const LONGEST_PAUSE: Duration = Duration::from_secs(120);

/// Flatpak puts them into the group of the app they are for, but the app hasn't started
/// them.
const HELPERS: [&str; 2] = ["bwrap", "xdg-dbus-proxy"];

/// What the settings say below the limit.
pub fn ram_limit_hint() -> &'static str {
    let can_reclaim = own_group().is_some_and(|group| group.join(RECLAIM).exists());
    match swap() {
        _ if !can_reclaim => "Needs Linux 5.19 and systemd",
        Some(swap) if swap.total == 0 => "Needs swap, and there is none here",
        _ => {
            let read = |file| fs::read_to_string(file).unwrap_or_default();
            let zswap = read("/sys/module/zswap/parameters/enabled");
            match is_compressed(&read("/proc/swaps"), &zswap) {
                true => "Hidden only",
                false => "Hidden only, faster with compressed swap (zram)",
            }
        }
    }
}

/// Whether the swap is in the RAM itself, or goes through it first. `swaps` is
/// `/proc/swaps`.
fn is_compressed(swaps: &str, zswap: &str) -> bool {
    swaps.lines().any(|line| line.contains("zram")) || zswap.trim() == "Y"
}

/// What the settings say if Linux could keep equal memory of several clients only once,
/// but nobody has switched that on.
pub fn merging_hint() -> Option<&'static str> {
    let runs = fs::read_to_string("/sys/kernel/mm/ksm/run").ok()?;
    (runs.trim() == "0").then_some(MERGING)
}

const MERGING: &str = "Accounts can share equal memory. Turn it on once as root: \
     echo 1 > /sys/kernel/mm/ksm/run";

/// Lets Linux give the client less memory. Whatever it doesn't know changes nothing.
pub(super) fn with_less(command: &mut Command) {
    command.env(ALLOCATOR.0, ALLOCATOR.1);
    // SAFETY: between the two programs it only asks Linux for something, which is allowed
    // there. All that the program starts later gets it too.
    unsafe {
        command.pre_exec(|| {
            let (on, none): (libc::c_ulong, libc::c_ulong) = (1, 0);
            // No pages of 2 MB that are hardly used.
            libc::prctl(libc::PR_SET_THP_DISABLE, on, none, none, none);
            // Equal pages may be kept only once, see `merging_hint`.
            libc::prctl(libc::PR_SET_MEMORY_MERGE, on, none, none, none);
            Ok(())
        });
    }
}

/// `command`, opened in a group of its own. As it was where the system has none.
pub(super) fn in_own_group(command: Command) -> Command {
    if !can_open_in_group() {
        return command;
    }
    // It becomes the program, so the process stays the same.
    let mut around = Command::new("systemd-run");
    around
        .args(GROUP_OF_ITS_OWN)
        .arg(command.get_program())
        .args(command.get_args());
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => around.env(name, value),
            None => around.env_remove(name),
        };
    }
    if let Some(folder) = command.get_current_dir() {
        around.current_dir(folder);
    }
    around
}

const GROUP_OF_ITS_OWN: [&str; 5] = ["--user", "--scope", "--quiet", "--collect", "--"];

fn can_open_in_group() -> bool {
    static CAN: OnceLock<bool> = OnceLock::new();
    *CAN.get_or_init(|| {
        let listens = folders::running().is_some_and(|one| one.join("systemd/private").exists());
        listens
            && find_program("systemd-run").is_some_and(|program| {
                let mut trial = Command::new(program);
                trial.args(GROUP_OF_ITS_OWN).arg("true");
                trial
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                trial.status().is_ok_and(|status| status.success())
            })
    })
}

/// From now on this client has about so many bytes in RAM. None ends that: what was
/// moved comes back when it is needed.
pub(super) fn limit(client: Process, most: Option<u64>) {
    let mut kept = kept();
    kept.retain(|one| one.client != client);
    if let Some(most) = most {
        kept.push(Kept::new(client, most, false));
        begin();
    }
}

/// Moves what is above so many bytes out of the RAM, once. Does nothing if it has a
/// limit.
pub(super) fn trim(client: Process, above: u64) {
    let mut kept = kept();
    // Without a number a limit follows, and that one does it.
    if above > 0 && kept.iter().all(|one| one.client != client) {
        kept.push(Kept::new(client, above, true));
        begin();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kept {
    client: Process,
    most: u64,
    is_once: bool,
    next: Instant,
    pause: Duration,
}

impl Kept {
    fn new(client: Process, most: u64, is_once: bool) -> Kept {
        Kept {
            client,
            most,
            is_once,
            next: Instant::now(),
            pause: LOOK_EVERY,
        }
    }

    fn is_same(&self, other: &Kept) -> bool {
        (self.client, self.most, self.is_once) == (other.client, other.most, other.is_once)
    }

    fn is_wanted(&self) -> bool {
        kept().iter().any(|one| one.is_same(self))
    }

    /// When to look again. None if that makes no sense.
    fn after(mut self, saw: Saw, now: Instant) -> Option<Kept> {
        self.pause = match saw {
            Saw::NoGroup => return None,
            _ if self.is_once => return None,
            Saw::Little => LOOK_EVERY,
            Saw::Much => (self.pause * 2).min(LONGEST_PAUSE),
        };
        self.next = now + self.pause;
        Some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Saw {
    /// It has ended, or Linux doesn't let the launcher do it.
    NoGroup,
    /// Not more than it may have.
    Little,
    /// Too much, and some of it was moved if there was room.
    Much,
}

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
static CHANGED: Condvar = Condvar::new();

fn kept() -> MutexGuard<'static, Vec<Kept>> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Moving takes a while, so a thread of its own does it. It sleeps if there is nothing.
fn begin() {
    static BEGUN: Once = Once::new();
    BEGUN.call_once(|| {
        let _ = thread::Builder::new().name("memory".into()).spawn(keep);
    });
    CHANGED.notify_all();
}

fn keep() {
    let mut list = kept();
    loop {
        let now = Instant::now();
        let Some(first) = list.iter().min_by_key(|one| one.next).copied() else {
            list = CHANGED.wait(list).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        if first.next > now {
            let waited = CHANGED.wait_timeout(list, first.next - now);
            list = waited.unwrap_or_else(PoisonError::into_inner).0;
            continue;
        }
        drop(list);
        let may_go_on = || first.is_wanted() && swap().is_some_and(|swap| swap.has_room());
        let saw = look(&groups_of(first.client), first.most, may_go_on);
        list = kept();
        // Somebody could have changed it meanwhile.
        if let Some(at) = list.iter().position(|one| one.is_same(&first)) {
            match first.after(saw, Instant::now()) {
                Some(next) => list[at] = next,
                None => drop(list.remove(at)),
            }
        }
    }
}

fn look(groups: &[PathBuf], most: u64, may_go_on: impl Fn() -> bool) -> Saw {
    if groups.is_empty() {
        return Saw::NoGroup;
    }
    let in_ram = |group: &PathBuf| number(&group.join("memory.current")).unwrap_or(0);
    let all = || groups.iter().map(in_ram).sum::<u64>();
    // A little more is not worth the work.
    if all() <= most + most / 8 {
        return Saw::Little;
    }
    // Not more than that at once: one that needs it gets it back just as fast.
    let mut left = all().saturating_sub(most);
    while may_go_on() {
        let above = all().saturating_sub(most).min(left).min(PART);
        let Some(group) = groups.iter().max_by_key(|group| in_ram(group)) else {
            break;
        };
        // It fails if Linux finds nothing more to move.
        if above == 0 || reclaim(group, above).is_err() {
            break;
        }
        left -= above;
    }
    Saw::Much
}

fn reclaim(group: &Path, bytes: u64) -> io::Result<()> {
    let mut file = fs::File::options().write(true).open(group.join(RECLAIM))?;
    // All at once: every write is a question of its own.
    file.write(bytes.to_string().as_bytes()).map(drop)
}

/// The groups that have this client in them and nobody else but its helpers.
fn groups_of(client: Process) -> Vec<PathBuf> {
    let all = tree::all();
    let members = tree::below(client, &all);
    let mut pids: HashSet<u32> = members.iter().map(|one| one.pid).collect();
    let own: HashSet<PathBuf> = pids.iter().filter_map(|&pid| group_of(pid)).collect();
    let helpers = all
        .iter()
        .filter(|(_, stat)| HELPERS.contains(&&*stat.name));
    pids.extend(helpers.map(|(pid, _)| *pid));
    only_with(own, &pids)
}

fn only_with(groups: HashSet<PathBuf>, pids: &HashSet<u32>) -> Vec<PathBuf> {
    let has_no_other = |group: &PathBuf| {
        let inside = processes_in(group);
        inside.is_some_and(|inside| inside.iter().all(|pid| pids.contains(pid)))
    };
    let own: Vec<PathBuf> = groups.into_iter().filter(has_no_other).collect();
    // One inside another counts there already.
    let is_inside = |group: &&PathBuf| {
        let mut others = own.iter().filter(|other| other != group);
        others.any(|other| group.starts_with(other))
    };
    own.iter().filter(|one| !is_inside(one)).cloned().collect()
}

/// Also of those inside it. None if Linux doesn't tell.
fn processes_in(group: &Path) -> Option<Vec<u32>> {
    let text = fs::read_to_string(group.join("cgroup.procs")).ok()?;
    let mut pids: Vec<u32> = text
        .lines()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    for entry in fs::read_dir(group).ok()? {
        let entry = entry.ok()?;
        if entry.file_type().ok()?.is_dir() {
            pids.extend(processes_in(&entry.path())?);
        }
    }
    Some(pids)
}

fn own_group() -> Option<PathBuf> {
    group_of(std::process::id())
}

fn group_of(pid: u32) -> Option<PathBuf> {
    let path = group_in(&fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?)?;
    Some(Path::new(GROUPS).join(path))
}

/// Without the slash in front. None for the one that has everything in it.
fn group_in(text: &str) -> Option<PathBuf> {
    let path = text.lines().find_map(|line| line.strip_prefix("0::/"))?;
    let is_plain = |part| matches!(part, Component::Normal(_));
    let path = Path::new(path);
    (path.components().next().is_some() && path.components().all(is_plain))
        .then(|| path.to_path_buf())
}

fn number(file: &Path) -> Option<u64> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

/// In bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Swap {
    total: u64,
    free: u64,
}

impl Swap {
    /// Some systems end programs when it is nearly full.
    fn has_room(self) -> bool {
        self.total > 0 && self.free >= self.total / 4
    }

    fn of(meminfo: &str) -> Option<Swap> {
        Some(Swap {
            total: meter::kilobytes(meminfo, "SwapTotal:")?,
            free: meter::kilobytes(meminfo, "SwapFree:")?,
        })
    }
}

fn swap() -> Option<Swap> {
    Swap::of(&fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(test)]
mod tests {
    use super::super::runtimes::Kind;
    use super::super::{processes, sober};
    use super::*;
    use crate::platform::measuring::Measure;
    use std::cell::Cell;
    use std::env;
    use std::process::Child;
    use std::thread::sleep;

    const MB: u64 = 1024 * 1024;
    /// Where the program that needs a lot looks what to do, and says how it is.
    const FOLDER: &str = "TANDEM_NEEDS_MEMORY";

    fn group(folder: &Path, name: &str, pids: &str) -> PathBuf {
        let group = folder.join(name);
        fs::create_dir_all(&group).unwrap();
        fs::write(group.join("cgroup.procs"), pids).unwrap();
        group
    }

    #[test]
    fn reads_which_group_a_process_is_in() {
        let own = "user.slice/user-1000.slice/user@1000.service/app.slice/app-x.scope";
        assert_eq!(group_in(&format!("0::/{own}\n")), Some(own.into()));
        // An older kind of groups is listed before.
        assert_eq!(
            group_in(&format!("1:cpu:/a\n0::/{own}\n")),
            Some(own.into())
        );
        for bad in ["0::/", "0::/../other", "4:memory:/a", ""] {
            assert_eq!(group_in(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_group_without_anybody_else_is_touched() {
        let folder = tempfile::tempdir().unwrap();
        let alone = group(folder.path(), "alone", "10\n11\n");
        let shared = group(folder.path(), "shared", "12\n99\n");
        let inside = group(&alone, "inside", "13\n");
        // Somebody else is only further inside.
        let around = group(folder.path(), "around", "14\n");
        group(&around, "inside", "98\n");
        let gone = folder.path().join("gone");
        let groups = HashSet::from([alone.clone(), shared, inside, around, gone]);
        let pids = HashSet::from([10, 11, 12, 13, 14]);
        assert_eq!(only_with(groups, &pids), [alone]);
    }

    #[test]
    fn a_client_that_needs_more_is_left_alone_longer_and_longer() {
        let client = Process::at(std::process::id()).unwrap();
        let now = Instant::now();
        let mut kept = Kept::new(client, 1, false);
        for seconds in [10, 20, 40, 80, 120, 120] {
            kept = kept.after(Saw::Much, now).unwrap();
            assert_eq!(kept.next, now + Duration::from_secs(seconds));
        }
        kept = kept.after(Saw::Little, now).unwrap();
        assert_eq!(kept.next, now + LOOK_EVERY);
        assert_eq!(kept.after(Saw::NoGroup, now), None);
        let once = Kept::new(client, 1, true);
        assert_eq!(once.after(Saw::Much, now), None);
    }

    #[test]
    fn swap_is_never_filled() {
        let swap = |total, free| {
            let text = format!("MemTotal: 9 kB\nSwapTotal: {total} kB\nSwapFree:  {free} kB\n");
            Swap::of(&text).unwrap().has_room()
        };
        assert!(swap(1000, 1000) && swap(1000, 250));
        assert!(!swap(1000, 249) && !swap(0, 0));
        assert_eq!(Swap::of("MemTotal: 9 kB"), None);
    }

    #[test]
    fn knows_whether_the_swap_is_compressed() {
        let title = "Filename\t\t\tType\t\tSize\tUsed\tPriority\n";
        let zram = format!("{title}/dev/zram0   partition\t8388604\t0\t100\n");
        let disk = format!("{title}/swap.img    file\t8388604\t0\t-2\n");
        assert!(is_compressed(&zram, "N\n"));
        assert!(is_compressed(&disk, "Y\n"));
        assert!(!is_compressed(&disk, "N\n") && !is_compressed(&disk, ""));
    }

    #[test]
    fn what_a_client_starts_has_no_huge_pages_either() {
        let mut command = Command::new("sh");
        command.args(["-c", "sh -c 'cat /proc/self/status; env'"]);
        with_less(&mut command);
        let output = command.output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(&format!("{}={}", ALLOCATOR.0, ALLOCATOR.1)));
        // Older ones don't tell.
        if text.contains("THP_enabled:") {
            assert!(text.contains("THP_enabled:\t0"), "{text}");
        }
    }

    #[test]
    fn little_is_left_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let one = group(folder.path(), "one", "");
        let has = |bytes: u64| fs::write(one.join("memory.current"), bytes.to_string()).unwrap();
        let groups = [one.clone()];
        has(112);
        assert_eq!(look(&groups, 100, || true), Saw::Little);
        has(113);
        assert_eq!(look(&groups, 100, || false), Saw::Much);
        assert!(!one.join(RECLAIM).exists());
        assert_eq!(look(&[], 100, || true), Saw::NoGroup);
    }

    #[test]
    fn one_that_gets_everything_back_at_once_is_not_worked_on_without_end() {
        let folder = tempfile::tempdir().unwrap();
        let one = group(folder.path(), "one", "");
        // It never has less, whatever is moved.
        fs::write(one.join("memory.current"), (5 * PART).to_string()).unwrap();
        fs::write(one.join(RECLAIM), "").unwrap();
        let asked = Cell::new(0);
        let may_go_on = || asked.replace(asked.get() + 1) < 100;
        assert_eq!(look(&[one], 2 * PART, may_go_on), Saw::Much);
        // Three parts, and then it stops.
        assert_eq!(asked.get(), 4);
    }

    fn program_in(folder: &Path) -> Command {
        let mut command = Command::new(env::current_exe().unwrap());
        let (_, module) = module_path!().split_once("::").unwrap();
        let name = format!("{module}::program");
        command.args(["--exact", &name, "--ignored", "--nocapture"]);
        command.env(FOLDER, folder);
        command
    }

    #[test]
    #[ignore = "not a test, another one starts it as a program"]
    fn program() {
        let Some(folder) = env::var_os(FOLDER).map(PathBuf::from) else {
            return;
        };
        // Nothing that could be made smaller.
        let mut seed = 1_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let all: Vec<u64> = (0..400 * MB / 8).map(|_| next()).collect();
        let sum = |part: &[u64]| part.iter().fold(0_u64, |sum, one| sum.wrapping_add(*one));
        let right = sum(&all);
        fs::write(folder.join("ready"), "").unwrap();
        let mut longest = Duration::ZERO;
        loop {
            // As a game does: a small part again and again, and rarely all.
            let began = Instant::now();
            std::hint::black_box(sum(&all[..(20 * MB / 8) as usize]));
            longest = longest.max(began.elapsed());
            fs::write(folder.join("longest"), longest.as_millis().to_string()).unwrap();
            if fs::remove_file(folder.join("all")).is_ok() {
                let is_right = sum(&all) == right;
                fs::write(folder.join("read"), is_right.to_string()).unwrap();
            }
            sleep(Duration::from_millis(50));
        }
    }

    struct Needy(Child, Process, tempfile::TempDir);

    impl Needy {
        fn start(around: fn(Command) -> Command) -> Needy {
            let folder = tempfile::tempdir().unwrap();
            let child = around(program_in(folder.path())).spawn().unwrap();
            let process = Process::at(child.id()).unwrap();
            let needy = Needy(child, process, folder);
            needy.wait_for("ready");
            needy
        }

        fn wait_for(&self, name: &str) -> String {
            let until = Instant::now() + Duration::from_secs(180);
            loop {
                match fs::read_to_string(self.2.path().join(name)) {
                    Ok(text) => return text,
                    Err(_) => assert!(Instant::now() < until, "no {name}"),
                }
                sleep(Duration::from_millis(100));
            }
        }

        fn reads_all(&self) -> bool {
            let _ = fs::remove_file(self.2.path().join("read"));
            fs::write(self.2.path().join("all"), "").unwrap();
            sleep(Duration::from_millis(200));
            self.wait_for("read") == "true"
        }

        fn in_ram(&self) -> u64 {
            let members = tree::below(self.1, &tree::all());
            let of = |one: &Process| {
                let text = fs::read_to_string(format!("/proc/{}/status", one.pid)).ok()?;
                meter::kilobytes(&text, "VmRSS:")
            };
            members.iter().filter_map(of).sum()
        }
    }

    impl Drop for Needy {
        fn drop(&mut self) {
            for one in tree::below(self.1, &tree::all()) {
                one.signal(libc::SIGKILL);
            }
            let _ = self.0.wait();
        }
    }

    #[test]
    #[ignore = "needs a session of systemd and 1 GB of swap"]
    fn a_real_program_stays_below_its_limit_and_loses_nothing() {
        assert_eq!(ram_limit_hint(), "Hidden only");
        let needy = Needy::start(in_own_group);
        // It is the program itself, not somebody around it.
        assert_eq!(
            tree::program(needy.1.pid),
            tree::program(std::process::id())
        );
        println!("groups: {:?}", groups_of(needy.1));
        assert_eq!(groups_of(needy.1).len(), 1);
        println!("before: {} MB", needy.in_ram() / MB);
        assert!(needy.in_ram() > 350 * MB);

        let began = Instant::now();
        limit(needy.1, Some(150 * MB));
        while needy.in_ram() > 170 * MB {
            assert!(
                began.elapsed() < Duration::from_secs(90),
                "{}",
                needy.in_ram()
            );
            sleep(Duration::from_millis(200));
        }
        println!("{} MB after {:?}", needy.in_ram() / MB, began.elapsed());

        // It may need more for a moment, and then goes down again by itself.
        assert!(needy.reads_all());
        println!("read all of it: {} MB", needy.in_ram() / MB);
        let began = Instant::now();
        while needy.in_ram() > 170 * MB {
            assert!(
                began.elapsed() < Duration::from_secs(150),
                "{}",
                needy.in_ram()
            );
            sleep(Duration::from_millis(200));
        }
        println!("{} MB after {:?}", needy.in_ram() / MB, began.elapsed());

        limit(needy.1, None);
        assert!(needy.reads_all());
        sleep(Duration::from_secs(20));
        println!("without a limit: {} MB", needy.in_ram() / MB);
        assert!(needy.in_ram() > 350 * MB);
        println!("longest wait: {} ms", needy.wait_for("longest"));

        trim(needy.1, 200 * MB);
        sleep(Duration::from_secs(20));
        println!("trimmed: {} MB", needy.in_ram() / MB);
        assert!(needy.in_ram() < 230 * MB);
        assert!(kept().is_empty());
    }

    #[test]
    #[ignore = "needs a session of systemd and 1 GB of swap"]
    fn who_shares_a_group_is_left_alone() {
        let needy = Needy::start(|command| command);
        assert_eq!(groups_of(needy.1), Vec::<PathBuf>::new());
        limit(needy.1, Some(100 * MB));
        sleep(Duration::from_secs(8));
        assert!(needy.in_ram() > 350 * MB);
        assert!(kept().is_empty());
    }

    #[test]
    #[ignore = "needs the above, and a Flatpak called like Sober that starts `program`"]
    fn a_real_sandbox_has_a_group_and_shows_what_it_uses() {
        let needy = Needy::start(|command| {
            let folder = command.get_envs().next().unwrap().1.unwrap();
            let mut env = std::ffi::OsString::from(format!("--env={FOLDER}="));
            env.push(folder);
            let mut sandboxed = Command::new("flatpak");
            sandboxed.args(["run", "--user"]).arg(env).arg(sober::APP);
            sandboxed
        });
        // Found by what Flatpak notes, not because the launcher has started it.
        assert_eq!(processes::find(needy.1.pid), Some((needy.1, Kind::Sober)));
        let groups = groups_of(needy.1);
        println!("groups: {groups:?}");
        assert_eq!(groups.len(), 1);

        let members = tree::below(needy.1, &tree::all());
        let names: Vec<_> = members.iter().map(|one| tree::program(one.pid)).collect();
        println!("in it: {names:?}");
        let mut gauge = meter::Gauge::default();
        let used = gauge.measure(&[needy.1.pid]).unwrap().clients;
        println!("{used:?}");
        assert_eq!((used[0].gpu, used[0].vram), (Some(0.), Some(0)));

        limit(needy.1, Some(150 * MB));
        let began = Instant::now();
        while needy.in_ram() > 180 * MB {
            assert!(
                began.elapsed() < Duration::from_secs(90),
                "{}",
                needy.in_ram()
            );
            sleep(Duration::from_millis(200));
        }
        println!("{} MB after {:?}", needy.in_ram() / MB, began.elapsed());
        limit(needy.1, None);
        assert!(needy.reads_all());
    }
}
