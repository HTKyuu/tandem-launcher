//! Keeps a program on a single processor core. Several share one when there are more
//! programs than cores.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    GetProcessAffinityMask, PROCESS_ACCESS_RIGHTS, SetProcessAffinityMask,
};

use super::processes::{Process, ROBLOX, list};

/// Changes nothing if it has only one already. The handle needs the rights to query and
/// to set information.
pub fn keep_on_one(program: HANDLE) {
    let Some((own, all)) = cores_of(program) else {
        return;
    };
    if own.count_ones() == 1 {
        return;
    }
    let clients = list(ROBLOX).unwrap_or_default().into_iter();
    let taken: Vec<usize> = clients
        .filter_map(|pid| Process::open(pid, ROBLOX, PROCESS_ACCESS_RIGHTS(0)))
        .filter_map(|client| Some(cores_of(client.handle())?.0))
        .collect();
    if let Some(core) = freest(all, &taken) {
        set(program, core);
    }
}

/// Only if it has a single one: somebody else may have chosen some for it.
pub fn give_all(program: HANDLE) {
    if let Some((own, all)) = cores_of(program)
        && own.count_ones() == 1
    {
        set(program, all);
    }
}

/// Those that the program may use, and those that there are. One bit for each.
fn cores_of(program: HANDLE) -> Option<(usize, usize)> {
    let (mut own, mut all) = (0, 0);
    // SAFETY: both outlive the call, and the handle is open.
    unsafe { GetProcessAffinityMask(program, &mut own, &mut all) }.ok()?;
    Some((own, all))
}

fn set(program: HANDLE, cores: usize) {
    // Fails only if the program just ended.
    // SAFETY: the handle is open.
    let _ = unsafe { SetProcessAffinityMask(program, cores) };
}

/// The one that the fewest programs are kept on, of several the last one: Windows does
/// much of its own work on the first ones. `taken` is what each program may use.
fn freest(all: usize, taken: &[usize]) -> Option<usize> {
    let cores = (0..usize::BITS).rev().map(|at| 1usize << at);
    let kept_on = |core: &usize| taken.iter().filter(|&own| own == core).count();
    cores.filter(|core| all & core != 0).min_by_key(kept_on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_spread_over_the_cores_and_share_them_then() {
        let all = 0b1111;
        let mut taken = vec![all];
        for core in [0b1000, 0b100, 0b10, 0b1, 0b1000] {
            assert_eq!(freest(all, &taken), Some(core));
            taken.push(core);
        }
        // The one that was closed leaves room.
        taken.retain(|&own| own != 0b10);
        assert_eq!(freest(all, &taken), Some(0b10));
        assert_eq!(freest(0, &taken), None);
    }
}
