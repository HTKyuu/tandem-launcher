//! Measures what clients use of the computer: CPU, memory and graphics card, each with
//! all of its processes. What a driver doesn't tell stays unknown.

use std::collections::HashMap;
use std::time::Instant;
use std::{fs, mem, thread};

use super::cards::Open;
use super::nvidia::Nvidia;
use super::processes::{HELPERS, Process, find};
use super::tree;
use crate::platform::measuring::{CLOSE_AFTER, Measure, Meter, SECOND_LOOK_AFTER};
use crate::platform::{ClientUse, Reading};

/// Only measures Roblox clients.
pub fn start() -> Meter {
    Meter::of(Gauge::default)
}

#[derive(Default)]
pub(super) struct Gauge {
    /// From the last look, and when that was.
    before: HashMap<Process, Before>,
    at: Option<Instant>,
    /// Only once a client uses such a card. None inside if it can't be asked.
    nvidia: Option<Option<Nvidia>>,
}

struct Before {
    /// How much CPU time each process had used.
    ticks: HashMap<Process, u64>,
    cards: Open,
}

impl Measure for Gauge {
    fn measure(&mut self, pids: &[u32]) -> Option<Reading> {
        let free = free_memory(&fs::read_to_string("/proc/meminfo").ok()?)?;
        let clients: Vec<Process> = pids
            .iter()
            .filter_map(|&pid| find(pid).map(|(process, _)| process))
            .collect();
        let is_fresh = self.at.is_some_and(|at| at.elapsed() <= CLOSE_AFTER);
        let is_known = |client| self.before.contains_key(client);
        if !is_fresh || !clients.iter().all(is_known) {
            self.look(&clients);
            thread::sleep(SECOND_LOOK_AFTER);
        }
        let clients = self.look(&clients);
        Some(Reading { clients, free })
    }
}

impl Gauge {
    /// Compares with the last look. Leaves out clients that weren't there then.
    fn look(&mut self, clients: &[Process]) -> Vec<ClientUse> {
        let before = mem::take(&mut self.before);
        let now = Instant::now();
        let passed = self.at.replace(now).map(|then| now.duration_since(then));
        let passed = passed.unwrap_or_default().as_secs_f64();
        let all = tree::all();
        let mut uses = Vec::new();
        for &client in clients {
            let members = tree::below(client, &all);
            if members.is_empty() {
                continue;
            }
            let used: HashMap<Process, u64> = members
                .iter()
                .filter_map(|one| Some((*one, all.get(&one.pid)?.used)))
                .collect();
            // Those only look after the sandbox, and some don't let others look.
            let name_of = |one: &Process| all.get(&one.pid).map_or("", |stat| &*stat.name);
            let draw = members
                .iter()
                .filter(|one| !HELPERS.contains(&name_of(one)));
            let cards = Open::of(draw.map(|one| one.pid));
            if let Some(before) = before.get(&client) {
                // One that is new has used all of it since.
                let since = |(one, used): (&Process, &u64)| {
                    used.saturating_sub(before.ticks.get(one).copied().unwrap_or(0))
                };
                let ticks = used.iter().map(since).sum();
                let mut card = cards.used_since(&before.cards, passed);
                if cards.nvidia {
                    let pids: Vec<u32> = members.iter().map(|one| one.pid).collect();
                    let nvidia = self.nvidia.get_or_insert_with(Nvidia::open);
                    let used = nvidia.as_ref().map(|nvidia| nvidia.used(&pids));
                    card = card.and(used.unwrap_or_default());
                }
                let memory: Vec<Memory> =
                    members.iter().filter_map(|one| memory(one.pid)).collect();
                uses.push(ClientUse {
                    pid: client.pid,
                    cpu: cpu_percent(ticks, passed),
                    ram: memory.iter().map(|one| one.ram).sum(),
                    reserved: memory.iter().map(|one| one.ram + one.swapped).sum(),
                    gpu: card.busy,
                    vram: card.vram,
                });
            }
            let ticks = used;
            self.before.insert(client, Before { ticks, cards });
        }
        uses
    }
}

fn cpu_percent(ticks: u64, passed: f64) -> f64 {
    // SAFETY: only asks for a number.
    let each_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let cores = thread::available_parallelism().map_or(1, usize::from) as f64;
    match passed > 0. {
        true => (ticks as f64 / each_second / passed / cores * 100.).clamp(0., 100.),
        false => 0.,
    }
}

/// In bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Memory {
    ram: u64,
    swapped: u64,
}

/// What a process shares with others counts for each only in part, or several clients
/// would seem to need more than there is.
fn memory(pid: u32) -> Option<Memory> {
    let read = |file: &str| fs::read_to_string(format!("/proc/{pid}/{file}"));
    if let Ok(text) = read("smaps_rollup") {
        let ram = kilobytes(&text, "Pss:")?;
        let swapped = kilobytes(&text, "SwapPss:").unwrap_or(0);
        return Some(Memory { ram, swapped });
    }
    // Some processes don't let others look that closely.
    let text = read("status").ok()?;
    Some(Memory {
        ram: kilobytes(&text, "VmRSS:")?,
        swapped: kilobytes(&text, "VmSwap:").unwrap_or(0),
    })
}

/// How many bytes programs can still have without swapping.
fn free_memory(meminfo: &str) -> Option<u64> {
    kilobytes(meminfo, "MemAvailable:")
}

/// In bytes. The files of Linux have it in kilobytes.
pub(super) fn kilobytes(text: &str, name: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix(name))?;
    let number: u64 = line.split_whitespace().next()?.parse().ok()?;
    number.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::super::processes::add_for_test;
    use super::super::runtimes::Kind;
    use super::*;
    use std::process::Command;

    #[test]
    fn reads_the_files_of_linux() {
        let text = "MemTotal:       16000000 kB\nMemFree:  10 kB\nMemAvailable:    8000 kB\n";
        assert_eq!(free_memory(text), Some(8000 * 1024));
        assert_eq!(free_memory("MemTotal: 1 kB"), None);
        let rollup = "55d0-7ffc ---p 00000000 00:00 0 [rollup]\nRss: 900 kB\nPss: 300 kB\n\
                      Pss_Dirty: 100 kB\nSwapPss: 5 kB\n";
        assert_eq!(kilobytes(rollup, "Pss:"), Some(300 * 1024));
        assert_eq!(kilobytes(rollup, "SwapPss:"), Some(5 * 1024));
    }

    #[test]
    fn a_client_counts_with_all_it_has_started() {
        // One core of work, by a process below the one that was started.
        let script = "(while :; do :; done) & wait";
        let mut client = Command::new("bash").args(["-c", script]).spawn().unwrap();
        thread::sleep(std::time::Duration::from_millis(200));
        let process = add_for_test(client.id(), Kind::Cordial);
        let mut other = Command::new("sleep").arg("60").spawn().unwrap();

        let reading = Gauge::default()
            .measure(&[process.pid, other.id()])
            .unwrap();
        for one in tree::below(process, &tree::all()) {
            one.signal(libc::SIGKILL);
        }
        client.wait().unwrap();
        other.kill().unwrap();
        other.wait().unwrap();

        assert!(reading.free > 0);
        let [used] = &reading.clients[..] else {
            panic!("{:?}", reading.clients);
        };
        assert_eq!(used.pid, process.pid);
        assert!(
            used.cpu > 0. && used.ram > 0 && used.reserved >= used.ram,
            "{used:?}"
        );
        // It has no graphics card open.
        assert_eq!((used.gpu, used.vram), (Some(0.), Some(0)));
    }
}
