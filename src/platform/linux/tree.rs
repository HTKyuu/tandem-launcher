//! Processes and what they have started, from `/proc`.

use std::collections::HashMap;
use std::path::Path;
use std::{fs, iter, mem};

/// A process that is known by its start too, because Linux uses its number again once
/// it has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Process {
    pub(crate) pid: u32,
    /// In ticks since the computer started.
    pub(crate) started: u64,
}

/// What `/proc/<pid>/stat` tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stat {
    pub name: String,
    pub parent: u32,
    /// How much CPU time it has used, in ticks.
    pub used: u64,
    pub started: u64,
}

impl Process {
    /// None if there is no such process anymore. One that has ended and is only still
    /// listed doesn't count.
    pub(crate) fn at(pid: u32) -> Option<Process> {
        let started = stat(pid)?.started;
        Some(Process { pid, started })
    }

    pub(crate) fn is_running(&self) -> bool {
        Process::at(self.pid) == Some(*self)
    }

    pub(super) fn signal(&self, signal: i32) {
        if let Ok(pid) = i32::try_from(self.pid)
            && pid > 1
            && self.is_running()
        {
            // SAFETY: this only sends a signal to a process that was just looked up.
            unsafe { libc::kill(pid, signal) };
        }
    }
}

fn stat(pid: u32) -> Option<Stat> {
    read_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn read_stat(text: &str) -> Option<Stat> {
    // The name can have spaces and brackets in it.
    let (front, rest) = text.rsplit_once(") ")?;
    let name = front.split_once('(')?.1.to_owned();
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if matches!(*parts.first()?, "Z" | "X" | "x") {
        return None;
    }
    let number = |at: usize| parts.get(at)?.parse::<u64>().ok();
    Some(Stat {
        name,
        parent: number(1)?.try_into().ok()?,
        used: number(11)?.saturating_add(number(12)?),
        started: number(19)?,
    })
}

/// All processes there are now.
pub(super) fn all() -> HashMap<u32, Stat> {
    let numbers = fs::read_dir("/proc").into_iter().flatten().flatten();
    numbers
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            Some((pid, stat(pid)?))
        })
        .collect()
}

/// The process and everything that was started by it, or by those. Itself first.
/// Nothing if it has ended.
pub(super) fn below(root: Process, all: &HashMap<u32, Stat>) -> Vec<Process> {
    if all
        .get(&root.pid)
        .is_none_or(|now| now.started != root.started)
    {
        return Vec::new();
    }
    let mut found = vec![root];
    let mut parents = vec![root.pid];
    while !parents.is_empty() {
        let last = mem::take(&mut parents);
        for (&pid, stat) in all {
            // One that is its own parent would never end.
            let is_new = || found.iter().all(|known| known.pid != pid);
            if last.contains(&stat.parent) && is_new() {
                let started = stat.started;
                found.push(Process { pid, started });
                parents.push(pid);
            }
        }
    }
    found
}

/// What has started it, and what has started that, up to the first process.
pub(super) fn above(pid: u32, all: &HashMap<u32, Stat>) -> impl Iterator<Item = u32> + '_ {
    let parent = |pid: &u32| Some(all.get(pid)?.parent).filter(|parent| parent != pid);
    // Processes that end meanwhile could make a circle.
    iter::successors(parent(&pid), move |pid| parent(pid)).take(all.len())
}

/// The file name of its program. None if this may not be known.
pub(super) fn program(pid: u32) -> Option<String> {
    let path = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let name = path.file_name()?.to_str()?;
    // Its file was replaced by an update meanwhile.
    Some(name.strip_suffix(" (deleted)").unwrap_or(name).to_owned())
}

/// What it was started with, without its own name. Empty if this may not be known.
pub(super) fn arguments(pid: u32) -> Vec<String> {
    let line = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let parts = line.split(|&byte| byte == 0).skip(1);
    parts
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

/// Whether something has this port of the computer itself.
pub(super) fn is_taken(port: u16) -> bool {
    let has = |file: &str| {
        let text = fs::read_to_string(Path::new("/proc/net").join(file));
        text.is_ok_and(|text| listens(&text, port))
    };
    has("tcp") || has("tcp6")
}

fn listens(table: &str, port: u16) -> bool {
    const LISTENS: &str = "0A";
    let port = format!(":{port:04X}");
    table.lines().skip(1).any(|line| {
        let mut parts = line.split_whitespace().skip(1);
        let own = parts.next().is_some_and(|own| own.ends_with(&port));
        own && parts.nth(1) == Some(LISTENS)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    fn line(name: &str, state: &str, parent: u32) -> String {
        format!(
            "77 ({name}) {state} {parent} 77 77 0 -1 4194304 100 0 0 0 30 12 0 0 20 0 1 0 5000 \
             9000 300 18446744073709551615"
        )
    }

    #[test]
    fn a_name_can_have_anything_in_it() {
        let stat = |name: &str| Stat {
            name: name.into(),
            parent: 5,
            used: 42,
            started: 5000,
        };
        for name in ["sober", "a b", "x) R 1 (y"] {
            assert_eq!(read_stat(&line(name, "S", 5)), Some(stat(name)), "{name}");
        }
        // It has ended, and nobody has asked for its result yet.
        assert_eq!(read_stat(&line("sober", "Z", 5)), None);
        assert_eq!(read_stat("77 (sober) S 5"), None);
        assert_eq!(read_stat(""), None);
    }

    #[test]
    fn finds_what_a_process_has_started() {
        let of = |parent, started| Stat {
            name: "x".into(),
            parent,
            used: 0,
            started,
        };
        let all = HashMap::from([
            (1, of(0, 1)),
            (10, of(1, 100)),
            (11, of(10, 101)),
            (12, of(11, 102)),
            (20, of(1, 103)),
        ]);
        let root = Process {
            pid: 10,
            started: 100,
        };
        let mut pids: Vec<u32> = below(root, &all).iter().map(|one| one.pid).collect();
        assert_eq!(pids[0], 10);
        pids.sort();
        assert_eq!(pids, [10, 11, 12]);
        // Its number belongs to another one now.
        let old = Process {
            started: 99,
            ..root
        };
        assert_eq!(below(old, &all), []);
    }

    #[test]
    fn a_process_that_ended_is_gone() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let process = Process::at(child.id()).unwrap();
        assert!(process.is_running());
        let own = Process::at(std::process::id()).unwrap();
        assert!(below(own, &all()).contains(&process));
        child.kill().unwrap();
        // Before anybody has waited for it, it is still listed.
        thread::sleep(Duration::from_millis(300));
        assert!(!process.is_running());
        child.wait().unwrap();
        assert!(!process.is_running());
    }

    #[test]
    fn knows_which_port_is_taken() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue\n   \
             0: 0100007F:D4B0 00000000:0000 0A 00000000:00000000 00:00000000\n   \
             1: 0100007F:1F90 0100007F:9C40 01 00000000:00000000 00:00000000\n";
        assert!(listens(table, 54448));
        // Only connected.
        assert!(!listens(table, 8080));
        assert!(!listens(table, 80));

        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        assert!(is_taken(door.local_addr().unwrap().port()));
    }
}
