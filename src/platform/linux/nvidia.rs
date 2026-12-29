//! Asks the driver of NVIDIA what programs use of its cards. Its library comes with the
//! driver, so it is only loaded where it is needed. Loading it wakes up a card that
//! sleeps: only do it if a client uses one.

use std::collections::HashMap;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::time::{SystemTime, UNIX_EPOCH};

use libloading::Library;

use super::cards::Used;

const LIBRARY: &str = "libnvidia-ml.so.1";
const SUCCESS: c_int = 0;
const NOT_FOUND: c_int = 6;
const TOO_SMALL: c_int = 7;
/// Older numbers don't count, in microseconds. The driver has new ones about every
/// second at the latest.
const RECENT: u64 = 1_500_000;

type Card = *mut c_void;
type Plain = unsafe extern "C" fn() -> c_int;
type Count = unsafe extern "C" fn(*mut c_uint) -> c_int;
type Find = unsafe extern "C" fn(c_uint, *mut Card) -> c_int;
type Samples = unsafe extern "C" fn(Card, *mut Sample, *mut c_uint, u64) -> c_int;
type Owners = unsafe extern "C" fn(Card, *mut c_uint, *mut Owner) -> c_int;

/// `nvmlProcessUtilizationSample_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    pid: c_uint,
    at: u64,
    /// Of the part that draws and calculates, in percent.
    busy: c_uint,
    _memory: c_uint,
    _encoder: c_uint,
    _decoder: c_uint,
}

/// `nvmlProcessInfo_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Owner {
    pid: c_uint,
    bytes: u64,
    _instances: [c_uint; 2],
}

const _: () = assert!(size_of::<Sample>() == 32 && size_of::<Owner>() == 24);

pub(super) struct Nvidia {
    cards: Vec<Card>,
    samples: Samples,
    owners: Owners,
    end: Plain,
    /// All of the above is in there.
    _library: Library,
}

impl Nvidia {
    /// None if there is no driver of NVIDIA, or one that can't tell.
    pub fn open() -> Option<Nvidia> {
        // SAFETY: the types are those of `nvml.h`, and nothing of the library is used
        // after it is gone.
        unsafe {
            let library = Library::new(LIBRARY).ok()?;
            let begin = *library.get::<Plain>(b"nvmlInit_v2\0").ok()?;
            let end = *library.get::<Plain>(b"nvmlShutdown\0").ok()?;
            let count = *library.get::<Count>(b"nvmlDeviceGetCount_v2\0").ok()?;
            let find = *library
                .get::<Find>(b"nvmlDeviceGetHandleByIndex_v2\0")
                .ok()?;
            let samples = *library
                .get::<Samples>(b"nvmlDeviceGetProcessUtilization\0")
                .ok()?;
            // The older one has the same numbers.
            let owners = *library
                .get::<Owners>(b"nvmlDeviceGetGraphicsRunningProcesses_v3\0")
                .or_else(|_| library.get(b"nvmlDeviceGetGraphicsRunningProcesses_v2\0"))
                .ok()?;
            if begin() != SUCCESS {
                return None;
            }
            let mut nvidia = Nvidia {
                cards: Vec::new(),
                samples,
                owners,
                end,
                _library: library,
            };
            let mut number = 0;
            if count(&mut number) == SUCCESS {
                for index in 0..number {
                    let mut card = null_mut();
                    if find(index, &mut card) == SUCCESS {
                        nvidia.cards.push(card);
                    }
                }
            }
            Some(nvidia)
        }
    }

    pub fn used(&self, pids: &[u32]) -> Used {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let since = now.map_or(0, |now| now.as_micros() as u64 - RECENT);
        let cards = self.cards.iter().map(|&card| Used {
            busy: self.samples(card, since).map(|all| busy(&all, pids)),
            vram: self.owners(card).and_then(|all| memory(&all, pids)),
        });
        cards.fold(Used::default(), Used::and)
    }

    fn samples(&self, card: Card, since: u64) -> Option<Vec<Sample>> {
        read_all(|list, count| {
            // SAFETY: `list` has room for `count` of them or is null.
            unsafe { (self.samples)(card, list, count, since) }
        })
    }

    fn owners(&self, card: Card) -> Option<Vec<Owner>> {
        // SAFETY: as above.
        read_all(|list, count| unsafe { (self.owners)(card, count, list) })
    }
}

impl Drop for Nvidia {
    fn drop(&mut self) {
        // SAFETY: the library is still loaded, and it was begun.
        unsafe { (self.end)() };
    }
}

/// Asks how many there are, then for those. None if the driver can't tell.
fn read_all<T: Copy + Default>(ask: impl Fn(*mut T, *mut c_uint) -> c_int) -> Option<Vec<T>> {
    let mut count = 0;
    match ask(null_mut(), &mut count) {
        SUCCESS | NOT_FOUND if count == 0 => return Some(Vec::new()),
        SUCCESS | TOO_SMALL => {}
        _ => return None,
    }
    // Some more could have come meanwhile.
    let room = count.checked_add(16)?;
    let mut all = vec![T::default(); room as usize];
    let mut count = room;
    match ask(all.as_mut_ptr(), &mut count) {
        SUCCESS => {
            all.truncate(count as usize);
            Some(all)
        }
        NOT_FOUND => Some(Vec::new()),
        _ => None,
    }
}

/// Only the last sample of each process counts.
fn busy(samples: &[Sample], pids: &[u32]) -> f64 {
    let mut last: HashMap<u32, Sample> = HashMap::new();
    // The driver sometimes has nonsense in there.
    let own = samples
        .iter()
        .filter(|one| one.busy <= 100 && pids.contains(&one.pid));
    for sample in own {
        let known = last.entry(sample.pid).or_insert(*sample);
        if known.at < sample.at {
            *known = *sample;
        }
    }
    let busy: u32 = last.values().map(|one| one.busy).sum();
    f64::from(busy.min(100))
}

/// None if the driver doesn't know it of one of them.
fn memory(owners: &[Owner], pids: &[u32]) -> Option<u64> {
    let own = owners.iter().filter(|one| pids.contains(&one.pid));
    own.map(|one| Some(one.bytes).filter(|&bytes| bytes != u64::MAX))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pid: u32, at: u64, busy: u32) -> Sample {
        Sample {
            pid,
            at,
            busy,
            ..Sample::default()
        }
    }

    #[test]
    fn the_last_sample_of_each_process_counts() {
        let samples = [
            sample(1, 20, 30),
            sample(1, 10, 90),
            sample(2, 10, 5),
            sample(3, 10, 40),
            sample(1, 30, 4_000_000),
        ];
        assert_eq!(busy(&samples, &[1, 2]), 35.);
        assert_eq!(busy(&samples, &[4]), 0.);
    }

    #[test]
    fn memory_nobody_knows_is_not_counted() {
        let owner = |pid, bytes| Owner {
            pid,
            bytes,
            ..Owner::default()
        };
        let owners = [owner(1, 100), owner(2, 50), owner(3, u64::MAX)];
        assert_eq!(memory(&owners, &[1, 2]), Some(150));
        assert_eq!(memory(&owners, &[1, 3]), None);
        assert_eq!(memory(&owners, &[9]), Some(0));
    }

    #[test]
    fn asks_twice_and_takes_what_is_there() {
        let ask = |list: *mut u32, count: *mut c_uint| {
            // SAFETY: `read_all` gives room for `count` of them, or null.
            unsafe {
                if list.is_null() {
                    *count = 2;
                    return TOO_SMALL;
                }
                assert!(*count >= 2);
                (*list, *list.add(1), *count) = (7, 8, 2);
            }
            SUCCESS
        };
        assert_eq!(read_all(ask), Some(vec![7, 8]));
        let none = read_all(|_: *mut u32, _| NOT_FOUND);
        assert_eq!(none, Some(Vec::new()));
        assert_eq!(read_all(|_: *mut u32, _| 3), None);
    }

    #[test]
    #[ignore = "needs a card of NVIDIA and its driver"]
    fn the_real_driver_answers() {
        let nvidia = Nvidia::open().expect("no driver");
        assert!(!nvidia.cards.is_empty());
        for &card in &nvidia.cards {
            println!("samples: {:?}", nvidia.samples(card, 0));
            println!("owners: {:?}", nvidia.owners(card));
        }
        println!("used: {:?}", nvidia.used(&[std::process::id()]));
    }
}
