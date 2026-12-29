//! How busy a client keeps the graphics card, and what it has in its memory. The
//! drivers of AMD, Intel and most others tell that for every file a program has open,
//! see `Documentation/gpu/drm-usage-stats.rst` of Linux. The one of NVIDIA has its own
//! way, see `nvidia`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// What some processes have open at one time.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Open {
    /// By card and number. The same one can be open in several processes.
    files: HashMap<(String, u64), Usage>,
    pub nvidia: bool,
    /// Whether all could be looked at.
    is_complete: bool,
}

/// Since it was opened.
#[derive(Debug, Default, PartialEq, Eq)]
struct Usage {
    engines: HashMap<String, Engine>,
    /// In bytes. None if the driver doesn't tell.
    vram: Option<u64>,
}

/// A part of the card. Each driver fills in one or the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Engine {
    /// In nanoseconds.
    busy: Option<u64>,
    cycles: Option<u64>,
    /// Those there were, whoever used them.
    all_cycles: Option<u64>,
    /// How many of the kind there are, if more than one.
    count: Option<u64>,
}

/// In percent and bytes. None if nobody can tell.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Used {
    pub busy: Option<f64>,
    pub vram: Option<u64>,
}

impl Used {
    /// The busiest card counts, but the memory of all.
    pub fn and(self, other: Used) -> Used {
        let vram = [self.vram, other.vram].into_iter().flatten();
        Used {
            busy: [self.busy, other.busy]
                .into_iter()
                .flatten()
                .reduce(f64::max),
            vram: vram.reduce(|a, b| a + b),
        }
    }
}

impl Open {
    pub fn of(pids: impl IntoIterator<Item = u32>) -> Open {
        Open::in_folder(Path::new("/proc"), pids)
    }

    fn in_folder(all: &Path, pids: impl IntoIterator<Item = u32>) -> Open {
        let mut open = Open {
            is_complete: true,
            ..Open::default()
        };
        for pid in pids {
            let folder = all.join(pid.to_string());
            let Ok(entries) = fs::read_dir(folder.join("fd")) else {
                // One that has ended uses nothing anymore.
                open.is_complete &= !folder.exists();
                continue;
            };
            for entry in entries.flatten() {
                let Ok(target) = fs::read_link(entry.path()) else {
                    continue;
                };
                if target.starts_with("/dev/dri") {
                    let info = folder.join("fdinfo").join(entry.file_name());
                    open.add(&fs::read_to_string(info).unwrap_or_default());
                } else if target.to_string_lossy().starts_with("/dev/nvidia") {
                    open.nvidia = true;
                }
            }
        }
        open
    }

    fn add(&mut self, info: &str) {
        let mut usage = Usage::default();
        let (mut card, mut id, mut driver) = (String::new(), None, "");
        // The best that the driver tells about each kind of memory.
        let mut regions: HashMap<&str, (u8, u64)> = HashMap::new();
        for line in info.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            let mut engine = |name: &str| *usage.engines.entry(name.to_owned()).or_default();
            // Those with a longer beginning come first.
            let (name, changed) = if key == "drm-driver" {
                driver = value;
                continue;
            } else if key == "drm-pdev" {
                card = value.to_owned();
                continue;
            } else if key == "drm-client-id" {
                id = value.parse().ok();
                continue;
            } else if let Some(name) = key.strip_prefix("drm-engine-capacity-") {
                let count = first_number(value);
                (
                    name,
                    Engine {
                        count,
                        ..engine(name)
                    },
                )
            } else if let Some(name) = key.strip_prefix("drm-engine-") {
                let busy = first_number(value);
                (
                    name,
                    Engine {
                        busy,
                        ..engine(name)
                    },
                )
            } else if let Some(name) = key.strip_prefix("drm-total-cycles-") {
                let all_cycles = first_number(value);
                (
                    name,
                    Engine {
                        all_cycles,
                        ..engine(name)
                    },
                )
            } else if let Some(name) = key.strip_prefix("drm-cycles-") {
                let cycles = first_number(value);
                (
                    name,
                    Engine {
                        cycles,
                        ..engine(name)
                    },
                )
            } else {
                let kinds = ["drm-total-", "drm-memory-", "drm-resident-"];
                for (rank, kind) in (0..).zip(kinds) {
                    if let Some(region) = key.strip_prefix(kind)
                        && let Some(bytes) = bytes(value)
                        && regions.get(region).is_none_or(|(known, _)| *known < rank)
                    {
                        regions.insert(region, (rank, bytes));
                    }
                }
                continue;
            };
            usage.engines.insert(name.to_owned(), changed);
        }
        // That one says nothing useful here, but there is another way to ask it.
        if driver == "nvidia-drm" {
            self.nvidia = true;
            return;
        }
        let Some(id) = id else {
            self.is_complete = false;
            return;
        };
        // "vram0" and the like at AMD and newer ones of Intel, "local0" at older ones.
        let is_own = |name: &&str| name.starts_with("vram") || name.starts_with("local");
        let own = regions.iter().filter(|(name, _)| is_own(name));
        let vram = own.map(|(_, (_, bytes))| bytes).sum();
        usage.vram = (!regions.is_empty()).then_some(vram);
        self.files.insert((card, id), usage);
    }

    /// `before` is from so many seconds ago.
    pub fn used_since(&self, before: &Open, seconds: f64) -> Used {
        if self.files.is_empty() {
            // Without a card nothing is used. NVIDIA is asked by itself.
            let is_sure = self.is_complete && !self.nvidia;
            return Used {
                busy: is_sure.then_some(0.),
                vram: is_sure.then_some(0),
            };
        }
        let mut parts: HashMap<(&str, &str), f64> = HashMap::new();
        for (key, usage) in &self.files {
            let old = before.files.get(key);
            for (name, engine) in &usage.engines {
                let old = old.and_then(|old| old.engines.get(name));
                if let Some(percent) = engine.percent_since(old, seconds) {
                    *parts.entry((&key.0, name)).or_default() += percent;
                }
            }
        }
        let known = self.files.values().filter_map(|usage| usage.vram);
        Used {
            busy: parts
                .into_values()
                .reduce(f64::max)
                .map(|busy| busy.min(100.)),
            vram: known.reduce(|a, b| a + b),
        }
    }
}

impl Engine {
    fn percent_since(&self, before: Option<&Engine>, seconds: f64) -> Option<f64> {
        let before = before.copied();
        let count = self.count.unwrap_or(1).max(1) as f64;
        let part = if let Some(busy) = self.busy {
            if seconds <= 0. {
                return None;
            }
            // One that is new has used all of it since.
            let old = before.and_then(|old| old.busy).unwrap_or(0);
            // A driver may count back for a moment.
            busy.saturating_sub(old) as f64 / 1e9 / seconds
        } else {
            let before = before?;
            let used = self.cycles?.saturating_sub(before.cycles?);
            match self.all_cycles?.saturating_sub(before.all_cycles?) {
                0 => return None,
                all => used as f64 / all as f64,
            }
        };
        Some(part / count * 100.)
    }
}

fn first_number(value: &str) -> Option<u64> {
    value.split_whitespace().next()?.parse().ok()
}

fn bytes(value: &str) -> Option<u64> {
    let mut parts = value.split_whitespace();
    let number: u64 = parts.next()?.parse().ok()?;
    let unit = match parts.next() {
        None => 1,
        Some("KiB") => 1024,
        Some("MiB") => 1024 * 1024,
        Some(_) => return None,
    };
    number.checked_mul(unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn open(infos: &[&str]) -> Open {
        let mut open = Open {
            is_complete: true,
            ..Open::default()
        };
        infos.iter().for_each(|info| open.add(info));
        open
    }

    fn amd(id: u32, gfx: u64) -> String {
        format!(
            "pos:\t0\nflags:\t02100002\ndrm-driver:\tamdgpu\ndrm-client-id:\t{id}\n\
             drm-pdev:\t0000:03:00.0\ndrm-total-vram:\t900 KiB\ndrm-shared-vram:\t0\n\
             drm-memory-vram:\t700 KiB\ndrm-memory-gtt:\t50 KiB\n\
             drm-engine-gfx:\t{gfx} ns\ndrm-engine-compute:\t5 ns\n"
        )
    }

    #[test]
    fn amd_tells_how_long_the_card_was_busy() {
        let before = open(&[&amd(1, 1_000_000_000)]);
        // The same one is open twice, and another one is new.
        let now = open(&[
            &amd(1, 1_500_000_000),
            &amd(1, 1_500_000_000),
            &amd(2, 200_000_000),
        ]);
        let used = now.used_since(&before, 2.);
        assert!((used.busy.unwrap() - 35.).abs() < 0.001, "{used:?}");
        assert_eq!(used.vram, Some(2 * 700 * 1024));
        // It counted back.
        assert_eq!(before.used_since(&now, 2.).busy, Some(0.));
    }

    #[test]
    fn intel_counts_cycles_or_has_several_of_a_kind() {
        let xe = |used: u32, all: u32| {
            format!(
                "drm-driver:\txe\ndrm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\n\
                 drm-total-system:\t0\ndrm-resident-vram0:\t3 MiB\ndrm-total-vram0:\t8 MiB\n\
                 drm-cycles-rcs:\t{used}\ndrm-total-cycles-rcs:\t{all}\n"
            )
        };
        let (before, now) = (open(&[&xe(100, 1000)]), open(&[&xe(350, 2000)]));
        let used = now.used_since(&before, 1.);
        assert_eq!((used.busy, used.vram), (Some(25.), Some(3 << 20)));
        // Nothing to compare with yet.
        assert_eq!(now.used_since(&open(&[]), 1.).busy, None);

        let i915 = |busy: u64| {
            format!(
                "drm-driver: i915\ndrm-client-id: 7\ndrm-pdev: 0000:00:02.0\n\
                 drm-total-system0: 5 MiB\ndrm-engine-render: 0 ns\n\
                 drm-engine-video: {busy} ns\ndrm-engine-capacity-video: 2\n"
            )
        };
        let used = open(&[&i915(1_000_000_000)]).used_since(&open(&[&i915(0)]), 1.);
        // It has no memory of its own.
        assert_eq!((used.busy, used.vram), (Some(50.), Some(0)));
    }

    #[test]
    fn what_nobody_tells_is_not_zero() {
        let none = Used::default();
        let nothing = open(&[]);
        assert_eq!(open(&["drm-driver: old\n"]).used_since(&nothing, 1.), none);
        let quiet = open(&["drm-driver: other\ndrm-client-id: 3\n"]);
        assert_eq!(quiet.used_since(&nothing, 1.), none);
        let nvidia = open(&["drm-driver: nvidia-drm\ndrm-client-id: 3\n"]);
        assert!(nvidia.nvidia);
        assert_eq!(nvidia.used_since(&nothing, 1.), none);
        assert_eq!(nothing.used_since(&nothing, 1.).busy, Some(0.));
    }

    #[test]
    fn two_cards_are_the_busier_one_with_the_memory_of_both() {
        let one = Used {
            busy: Some(10.),
            vram: Some(5),
        };
        let two = Used {
            busy: Some(30.),
            vram: Some(6),
        };
        let both = one.and(two);
        assert_eq!((both.busy, both.vram), (Some(30.), Some(11)));
        assert_eq!(one.and(Used::default()), one);
    }

    #[test]
    fn finds_the_files_of_a_card_among_all_that_are_open() {
        let all = tempfile::tempdir().unwrap();
        let folder = all.path().join("42");
        for name in ["fd", "fdinfo"] {
            fs::create_dir_all(folder.join(name)).unwrap();
        }
        let targets = [
            ("0", "/dev/null"),
            ("5", "/dev/dri/renderD128"),
            ("6", "/dev/nvidiactl"),
        ];
        for (number, target) in targets {
            symlink(target, folder.join("fd").join(number)).unwrap();
        }
        fs::write(folder.join("fdinfo/5"), amd(1, 9)).unwrap();
        // The last one has ended.
        let found = Open::in_folder(all.path(), [42, 43]);
        assert!(found.nvidia && found.is_complete);
        assert_eq!(found.files.len(), 1);

        // One that doesn't let others look.
        fs::create_dir(all.path().join("44")).unwrap();
        assert!(!Open::in_folder(all.path(), [44]).is_complete);
    }
}
