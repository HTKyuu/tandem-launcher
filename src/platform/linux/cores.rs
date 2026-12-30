//! Keeps a client on a single processor core. Several share one when there are more
//! clients than cores. Linux knows that for every thread, and what a thread starts gets
//! the same.

use std::os::unix::process::CommandExt;
use std::process::Command;
use std::{fs, mem};

use super::processes::{ROBLOX, list};
use super::tree::{self, Process};

/// How often new threads are looked for: one could start another one meanwhile.
const LOOKS: u32 = 3;

/// What the command starts has only one from the beginning, so it doesn't prepare for
/// more.
pub(super) fn start_on_one(command: &mut Command) {
    let Some(core) = next() else {
        return;
    };
    // SAFETY: between the two programs it only asks Linux for something, which is allowed
    // there. If that fails, it has all of them.
    unsafe {
        command.pre_exec(move || {
            set(0, &core);
            Ok(())
        });
    }
}

/// Changes nothing if it has only one already.
pub(super) fn keep_on_one(client: Process) {
    let has_all = cores_of(client.pid).is_some_and(|own| count(&own) > 1);
    if has_all && let Some(core) = next() {
        for_threads(client, |thread| set(thread, &core));
    }
}

/// Only those that have a single one: somebody else may have chosen some for it.
pub(super) fn give_all(client: Process) {
    if let Some(all) = cores_of(0) {
        for_threads(client, |thread| {
            if cores_of(thread).is_some_and(|own| count(&own) == 1) {
                set(thread, &all);
            }
        });
    }
}

/// Every thread of everything that belongs to the client, once.
fn for_threads(client: Process, change: impl Fn(u32)) {
    let mut done = Vec::new();
    for _ in 0..LOOKS {
        let before = done.len();
        for member in tree::below(client, &tree::all()) {
            let threads = fs::read_dir(format!("/proc/{}/task", member.pid));
            for thread in threads.into_iter().flatten().flatten() {
                let number = thread.file_name().to_str().and_then(|it| it.parse().ok());
                if let Some(number) = number.filter(|number| !done.contains(number)) {
                    change(number);
                    done.push(number);
                }
            }
        }
        if done.len() == before {
            return;
        }
    }
}

/// The one for the next client, of those that the launcher may use itself.
fn next() -> Option<libc::cpu_set_t> {
    let clients = list(ROBLOX).unwrap_or_default().into_iter();
    let taken: Vec<Vec<usize>> = clients
        .filter_map(|pid| Some(numbers(&cores_of(pid)?)))
        .collect();
    let core = freest(&numbers(&cores_of(0)?), &taken)?;
    // SAFETY: all zeros is one without any core, and the number came from such a one.
    unsafe {
        let mut only: libc::cpu_set_t = mem::zeroed();
        libc::CPU_SET(core, &mut only);
        Some(only)
    }
}

/// The one that the fewest clients are kept on, of several the last one: Linux does much
/// of its own work on the first ones. `taken` is what each client may use.
fn freest(all: &[usize], taken: &[Vec<usize>]) -> Option<usize> {
    let kept_on = |core: &usize| taken.iter().filter(|own| own[..] == [*core]).count();
    all.iter().rev().copied().min_by_key(kept_on)
}

/// Those that this thread may use. 0 is the one that asks. None if it is gone.
fn cores_of(thread: u32) -> Option<libc::cpu_set_t> {
    let thread = i32::try_from(thread).ok()?;
    // SAFETY: Linux writes at most as much as it is told.
    unsafe {
        let mut own: libc::cpu_set_t = mem::zeroed();
        let size = size_of::<libc::cpu_set_t>();
        (libc::sched_getaffinity(thread, size, &mut own) == 0).then_some(own)
    }
}

/// Fails only if it just ended.
fn set(thread: u32, cores: &libc::cpu_set_t) {
    if let Ok(thread) = i32::try_from(thread) {
        // SAFETY: it only reads as much as it is told.
        unsafe { libc::sched_setaffinity(thread, size_of::<libc::cpu_set_t>(), cores) };
    }
}

fn numbers(cores: &libc::cpu_set_t) -> Vec<usize> {
    // SAFETY: none of the numbers is above what fits.
    let has = |core: &usize| unsafe { libc::CPU_ISSET(*core, cores) };
    (0..libc::CPU_SETSIZE as usize).filter(has).collect()
}

fn count(cores: &libc::cpu_set_t) -> usize {
    numbers(cores).len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Stdio};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    #[test]
    fn clients_are_spread_over_the_cores_and_share_them_then() {
        let all = [0, 1, 4, 5];
        let mut taken = vec![all.to_vec()];
        for core in [5, 4, 1, 0, 5] {
            assert_eq!(freest(&all, &taken), Some(core));
            taken.push(vec![core]);
        }
        // The one that was closed leaves room.
        taken.retain(|own| own[..] != [1]);
        assert_eq!(freest(&all, &taken), Some(1));
        assert_eq!(freest(&[], &taken), None);
    }

    /// Ends all of it.
    struct Shell(Child);

    impl Shell {
        /// One that has started another one.
        fn start(change: fn(&mut Command)) -> Shell {
            let mut command = Command::new("bash");
            command.args(["-c", "sleep 60 & wait"]).stdin(Stdio::null());
            change(&mut command);
            let shell = Shell(command.spawn().unwrap());
            let until = Instant::now() + Duration::from_secs(10);
            while shell.cores().len() < 2 {
                assert!(Instant::now() < until, "it started nothing");
                sleep(Duration::from_millis(20));
            }
            shell
        }

        fn process(&self) -> Process {
            Process::at(self.0.id()).unwrap()
        }

        /// How many each of its processes has.
        fn cores(&self) -> Vec<usize> {
            let members = tree::below(self.process(), &tree::all());
            let of = |one: Process| Some(count(&cores_of(one.pid)?));
            members.into_iter().filter_map(of).collect()
        }
    }

    impl Drop for Shell {
        fn drop(&mut self) {
            for member in tree::below(self.process(), &tree::all()) {
                member.signal(libc::SIGKILL);
            }
            let _ = self.0.wait();
        }
    }

    #[test]
    fn a_client_has_one_core_with_all_it_started_until_it_gets_all_back() {
        let all = count(&cores_of(0).unwrap());
        let shell = Shell::start(|_| {});
        assert_eq!(shell.cores(), [all; 2]);
        keep_on_one(shell.process());
        assert_eq!(shell.cores(), [1; 2]);
        give_all(shell.process());
        assert_eq!(shell.cores(), [all; 2]);
        // The launcher itself never changes.
        assert_eq!(count(&cores_of(0).unwrap()), all);
    }

    #[test]
    fn one_that_starts_like_that_has_one_from_the_beginning() {
        let all = count(&cores_of(0).unwrap());
        let shell = Shell::start(start_on_one);
        assert_eq!(shell.cores(), [1; 2]);
        give_all(shell.process());
        assert_eq!(shell.cores(), [all; 2]);
    }
}
