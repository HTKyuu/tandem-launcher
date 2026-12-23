//! What each account uses, as the page gets it. The types in `src/state.ts` are
//! the same.

use serde::Serialize;
use windows::Win32::Foundation::RECT;

use crate::meter::Reading;

const GB: u64 = 1024 * 1024 * 1024;
/// So much stays free for everything else.
const KEPT_FREE: u64 = 2 * GB;
/// What a client reserves, as long as none is open to ask.
const USUALLY_RESERVED: u64 = 3 * GB / 2;

/// `cpu` and `gpu` in percent of the whole computer, the rest in bytes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub user_id: u64,
    pub cpu: f64,
    pub ram: u64,
    pub reserved: u64,
    /// None if Windows doesn't know, like `vram`.
    pub gpu: Option<f64>,
    pub vram: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    pub accounts: Vec<Usage>,
    pub total_cpu: f64,
    pub total_ram: u64,
    /// How many more accounts fit.
    pub room_for: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Details {
    pub pid: u32,
    pub window: Option<WindowSize>,
}

/// In pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
}

impl WindowSize {
    pub fn of(area: RECT) -> Option<WindowSize> {
        Some(WindowSize {
            width: u32::try_from(area.right - area.left).ok()?,
            height: u32::try_from(area.bottom - area.top).ok()?,
        })
    }
}

impl Load {
    /// `clients` are the accounts with their process ids. Leaves out those that
    /// weren't measured.
    pub fn new(clients: &[(u64, u32)], reading: &Reading) -> Load {
        let measured = |&(user_id, pid): &(u64, u32)| {
            let client = reading.clients.iter().find(|client| client.pid == pid)?;
            Some(Usage {
                user_id,
                cpu: client.cpu,
                ram: client.ram,
                reserved: client.reserved,
                gpu: client.gpu,
                vram: client.vram,
            })
        };
        let accounts: Vec<Usage> = clients.iter().filter_map(measured).collect();
        let reserved: Vec<u64> = accounts.iter().map(|usage| usage.reserved).collect();
        Load {
            // Each is rounded a little, so the sum could be more.
            total_cpu: accounts
                .iter()
                .map(|usage| usage.cpu)
                .sum::<f64>()
                .min(100.0),
            total_ram: accounts.iter().map(|usage| usage.ram).sum(),
            room_for: room_for(reading.free, &reserved),
            accounts,
        }
    }
}

/// How many more clients fit into the `free` bytes that can still be reserved.
/// `reserved` is what each open one has.
fn room_for(free: u64, reserved: &[u64]) -> u64 {
    let average = match reserved.iter().sum::<u64>() {
        0 => USUALLY_RESERVED,
        // Not less than 1, because it isn't 0.
        sum => sum.div_ceil(reserved.len() as u64),
    };
    free.saturating_sub(KEPT_FREE) / average
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::ClientUse;
    use serde_json::json;

    fn client(pid: u32, reserved: u64) -> ClientUse {
        ClientUse {
            pid,
            cpu: 1.25,
            ram: 300,
            reserved,
            gpu: Some(2.5),
            vram: Some(7),
        }
    }

    #[test]
    fn room_for_keeps_two_gigabytes() {
        assert_eq!(room_for(8 * GB, &[GB, 2 * GB]), 4);
        assert_eq!(room_for(8 * GB - 1, &[GB, 2 * GB]), 3);
        assert_eq!(room_for(2 * GB, &[GB]), 0);
        assert_eq!(room_for(GB, &[GB]), 0);
        assert_eq!(room_for(0, &[GB]), 0);
    }

    #[test]
    fn room_for_without_clients() {
        assert_eq!(room_for(5 * GB, &[]), 2);
        assert_eq!(room_for(5 * GB - 1, &[]), 1);
        assert_eq!(room_for(GB, &[]), 0);
        // Windows has nothing for a client that is just ending.
        assert_eq!(room_for(5 * GB, &[0]), 2);
    }

    #[test]
    fn accounts_get_the_numbers_of_their_clients() {
        let reading = Reading {
            clients: vec![client(20, 2 * GB), client(10, GB)],
            free: 8 * GB,
        };
        // The client of account 3 ended, or was opened after the reading.
        let load = Load::new(&[(1, 10), (2, 20), (3, 30)], &reading);

        let accounts: Vec<(u64, u64)> = load
            .accounts
            .iter()
            .map(|usage| (usage.user_id, usage.reserved))
            .collect();
        assert_eq!(accounts, [(1, GB), (2, 2 * GB)]);
        assert_eq!((load.total_cpu, load.total_ram), (2.5, 600));
        assert_eq!(load.room_for, 4);
    }

    #[test]
    fn the_total_is_never_more_than_the_whole_computer() {
        let busy = |pid| ClientUse {
            cpu: 60.0,
            ..client(pid, GB)
        };
        let reading = Reading {
            clients: vec![busy(10), busy(20)],
            free: 8 * GB,
        };
        let load = Load::new(&[(1, 10), (2, 20)], &reading);
        assert_eq!(load.total_cpu, 100.0);
    }

    #[test]
    fn the_json_is_what_the_page_expects() {
        let reading = Reading {
            clients: vec![ClientUse {
                gpu: None,
                vram: None,
                ..client(10, 3 * GB)
            }],
            free: 8 * GB,
        };
        let load = Load::new(&[(1, 10)], &reading);
        let usage = json!({
            "userId": 1, "cpu": 1.25, "ram": 300, "reserved": 3 * GB, "gpu": null, "vram": null,
        });
        let expected =
            json!({ "accounts": [usage], "totalCpu": 1.25, "totalRam": 300, "roomFor": 2 });
        assert_eq!(serde_json::to_value(load).unwrap(), expected);

        let area = RECT {
            left: -900,
            top: 40,
            right: -84,
            bottom: 678,
        };
        let details = Details {
            pid: 10,
            window: WindowSize::of(area),
        };
        let expected = json!({ "pid": 10, "window": { "width": 816, "height": 638 } });
        assert_eq!(serde_json::to_value(details).unwrap(), expected);
    }
}
