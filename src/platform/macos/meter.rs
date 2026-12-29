//! Measures what clients use of the Mac: CPU, memory and the graphics chip.
//!
//! Its memory is that of the Mac itself and counts as such, so there is none of its own
//! to tell.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Instant;
use std::{mem, thread};

use super::graphics;
use super::plain::{Pages, cpu_percent, free_memory, gpu_percent};
use super::processes::{Process, ROBLOX};
use crate::platform::measuring::{CLOSE_AFTER, Measure, Meter, SECOND_LOOK_AFTER};
use crate::platform::{ClientUse, Reading};

/// Only measures Roblox clients.
pub fn start() -> Meter {
    Meter::of(Gauge::default)
}

#[derive(Default)]
struct Gauge {
    /// From the last look.
    before: HashMap<Process, Before>,
}

/// What a client had used, and when that was.
struct Before {
    cpu: u64,
    /// None if this Mac doesn't tell.
    gpu: Option<u64>,
    at: Instant,
}

impl Measure for Gauge {
    fn measure(&mut self, pids: &[u32]) -> Option<Reading> {
        let free = free()?;
        let open = |pid: &u32| Process::open(*pid, ROBLOX);
        let clients: Vec<Process> = pids.iter().filter_map(open).collect();
        let is_known = |client| {
            let before = self.before.get(client);
            before.is_some_and(|before| before.at.elapsed() <= CLOSE_AFTER)
        };
        if !clients.iter().all(is_known) {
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
        let cores = thread::available_parallelism().map_or(1, usize::from);
        let graphics = (!clients.is_empty()).then(graphics::times).flatten();
        let mut uses = Vec::new();
        for client in clients {
            let now = Instant::now();
            let Some(used) = used_by(client) else {
                continue;
            };
            let time = used.ri_user_time.saturating_add(used.ri_system_time);
            // One that hasn't drawn anything yet isn't listed.
            let gpu = graphics.as_ref();
            let gpu = gpu.map(|all| all.get(&client.pid).copied().unwrap_or_default());
            let its = Before {
                cpu: time,
                gpu,
                at: now,
            };
            self.before.insert(*client, its);
            let Some(before) = before.get(client) else {
                continue;
            };
            let passed = now.duration_since(before.at).as_secs_f64();
            let drawn = before.gpu.zip(gpu);
            uses.push(ClientUse {
                pid: client.pid,
                cpu: cpu_percent(time.saturating_sub(before.cpu), unit(), passed, cores),
                // The number in Activity Monitor. It also counts what is compressed,
                // so it is what the client takes away from others too.
                ram: used.ri_phys_footprint,
                reserved: used.ri_phys_footprint,
                gpu: drawn.map(|(before, now)| gpu_percent(before, now, passed)),
                vram: None,
            });
        }
        uses
    }
}

/// None if it has ended.
fn used_by(client: &Process) -> Option<libc::rusage_info_v2> {
    // SAFETY: a plain struct of numbers, and the one that belongs to this version.
    unsafe {
        let mut used: libc::rusage_info_v2 = mem::zeroed();
        let result = libc::proc_pid_rusage(
            client.pid.try_into().ok()?,
            libc::RUSAGE_INFO_V2,
            (&raw mut used).cast(),
        );
        (result == 0 && client.is_running()).then_some(used)
    }
}

/// How long one step of the CPU time is, see `cpu_percent`.
#[allow(deprecated)]
fn unit() -> (u32, u32) {
    static UNIT: OnceLock<(u32, u32)> = OnceLock::new();
    *UNIT.get_or_init(|| {
        let mut unit = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: it outlives the call.
        unsafe { libc::mach_timebase_info(&mut unit) };
        (unit.numer, unit.denom)
    })
}

/// How many bytes programs can still have on this Mac without swapping.
fn free() -> Option<u64> {
    // SAFETY: plain structs of numbers with their own sizes.
    #[allow(deprecated)]
    unsafe {
        let mut total = 0_u64;
        let mut size = mem::size_of::<u64>();
        let asked = libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut total).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        );
        let mut pages: libc::vm_statistics64 = mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let counted = libc::host_statistics64(
            this_mac(),
            libc::HOST_VM_INFO64,
            (&raw mut pages).cast(),
            &mut count,
        );
        let page = u64::try_from(libc::sysconf(libc::_SC_PAGESIZE)).ok()?;
        let pages = Pages {
            internal: pages.internal_page_count.into(),
            purgeable: pages.purgeable_count.into(),
            wired: pages.wire_count.into(),
            compressor: pages.compressor_page_count.into(),
        };
        (asked == 0 && counted == 0).then(|| free_memory(total, page, pages))
    }
}

/// Asked for only once, because every question would keep something open.
#[allow(deprecated)]
fn this_mac() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // SAFETY: it has no conditions.
    *HOST.get_or_init(|| unsafe { libc::mach_host_self() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_mac_has_memory_and_a_clock() {
        let free = free().unwrap();
        assert!(free > 0 && free < 1 << 50, "{free}");
        let (numer, denom) = unit();
        assert!(numer > 0 && denom > 0);
    }

    #[test]
    fn another_program_is_never_measured() {
        let reading = Gauge::default().measure(&[std::process::id()]).unwrap();
        assert!(reading.clients.is_empty());
    }
}
