//! The note about the clients that are hidden now. Without it they would stay hidden
//! after a crash.

use std::fs;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// A client whose windows are hidden. Known by its start too, because
/// the number of a process is used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hidden {
    pub pid: u32,
    /// Whatever the system tells about it.
    pub started: (u64, u64),
}

/// Reads and changes the note. If it can't be written, they do stay hidden.
pub fn note(file: &Path, change: impl FnOnce(&mut Vec<Hidden>)) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let before = read_hidden(&fs::read_to_string(file).unwrap_or_default());
    let mut now = before.clone();
    change(&mut now);
    if now != before {
        let _ = fs::write(file, write_hidden(&now));
    }
}

/// One in every line. Leaves out what it doesn't understand.
fn read_hidden(text: &str) -> Vec<Hidden> {
    let read = |line: &str| {
        let mut parts = line.split(' ');
        let pid = parts.next()?.parse().ok()?;
        let started = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        parts.next().is_none().then_some(Hidden { pid, started })
    };
    text.lines().filter_map(read).collect()
}

fn write_hidden(all: &[Hidden]) -> String {
    let line = |one: &Hidden| format!("{} {} {}\n", one.pid, one.started.0, one.started.1);
    all.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_clients_are_read_as_they_were_written() {
        let hidden = |pid, second| Hidden {
            pid,
            started: (second, 5),
        };
        let all = [hidden(10, 1_766_000_000), hidden(11, 1_766_000_001)];
        let text = write_hidden(&all);
        assert_eq!(read_hidden(&text), all);
        // Half a line after a crash, and nonsense.
        assert_eq!(read_hidden(&text[..text.len() - 6]), all[..1]);
        assert_eq!(read_hidden("10 1\n10 1 2 3\nx 1 2\n\n-1 1 2"), []);
    }
}
