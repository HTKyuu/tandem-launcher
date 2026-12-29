//! The part that needs no Mac.

use std::path::Path;

use crate::model::automation::{INSIDE, Key, Spot};
use crate::platform::Picture;

/// An area of the screen in points, from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Whether the program at this path is the one of this name in an app of Roblox.
/// Another program could have the same name.
pub fn is_program(path: &Path, name: &str) -> bool {
    let mut parts = path.iter().rev().map(|part| part.to_string_lossy());
    parts.next().is_some_and(|file| file == name)
        && parts.next().is_some_and(|folder| folder == "MacOS")
        && parts.next().is_some_and(|folder| folder == "Contents")
        && parts
            .next()
            .is_some_and(|app| app.starts_with("Roblox") && app.ends_with(".app"))
}

/// The number of a key by its place on the keyboard, where a US one has it. That is
/// also how games name them.
pub fn codes(key: Key) -> Vec<u16> {
    let one = match key {
        Key::Letter(one) | Key::Digit(one) => match printed(one) {
            Some(code) => code,
            None => return Vec::new(),
        },
        Key::F(number) => {
            const F: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
            match F.get(usize::from(number).wrapping_sub(1)) {
                Some(code) => *code,
                None => return Vec::new(),
            }
        }
        Key::Left => 123,
        Key::Right => 124,
        Key::Down => 125,
        Key::Up => 126,
        Key::LeftThenRight => return vec![123, 124],
        Key::Space => 49,
        Key::Enter => 36,
        Key::Tab => 48,
        Key::Shift => 56,
        Key::Ctrl => 59,
    };
    vec![one]
}

fn printed(key: char) -> Option<u16> {
    // In the order of the codes from 0 on. The gaps are other keys.
    const KEYS: &str = "asdfhgzxcv bqweryt123465 97 80 ou ip lj k    nm";
    let at = KEYS.chars().position(|one| one == key && one != ' ')?;
    u16::try_from(at).ok()
}

/// Where a spot of the inside of a window is on the screen. The window may have
/// another size than the one the spot was picked in.
pub fn point_of(spot: Spot, window: Area, title_bar: f64) -> (f64, f64) {
    // The middle of that pixel.
    let part = |at: u16, of: u16| (f64::from(at) + 0.5) / f64::from(of);
    let height = (window.height - title_bar).max(0.);
    (
        window.x + part(spot.x, INSIDE.0) * window.width,
        window.y + title_bar + part(spot.y, INSIDE.1) * height,
    )
}

/// Cuts the title bar off a picture of a whole window, whose rows are `row` bytes
/// long. None if there is less than that.
pub fn without_title_bar(
    bytes: &[u8],
    row: usize,
    (width, height): (usize, usize),
    title_bar: usize,
) -> Option<Picture> {
    let inside = height.checked_sub(title_bar).filter(|&left| left > 0)?;
    if width == 0 || row < width * 4 {
        return None;
    }
    let mut bgra = Vec::with_capacity(width * inside * 4);
    for number in title_bar..height {
        let start = number * row;
        bgra.extend_from_slice(bytes.get(start..start + width * 4)?);
    }
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    Some(Picture {
        width: width.try_into().ok()?,
        height: inside.try_into().ok()?,
        bgra,
    })
}

/// A client whose windows are hidden. Known by its start too, see `Process`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hidden {
    pub pid: u32,
    /// Seconds and microseconds.
    pub started: (u64, u64),
}

/// One in every line. Leaves out what it doesn't understand.
pub fn read_hidden(text: &str) -> Vec<Hidden> {
    let read = |line: &str| {
        let mut parts = line.split(' ');
        let pid = parts.next()?.parse().ok()?;
        let started = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        parts.next().is_none().then_some(Hidden { pid, started })
    };
    text.lines().filter_map(read).collect()
}

pub fn write_hidden(all: &[Hidden]) -> String {
    let line = |one: &Hidden| format!("{} {} {}\n", one.pid, one.started.0, one.started.1);
    all.iter().map(line).collect()
}

/// How the memory of the computer is used, in pages.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pages {
    /// What programs have for themselves.
    pub internal: u64,
    /// Of those, what can be thrown away.
    pub purgeable: u64,
    pub wired: u64,
    /// What the compressed memory takes up.
    pub compressor: u64,
}

/// How many bytes of `total` no program needs, counted as Activity Monitor does. What
/// is only kept of files counts as free.
pub fn free_memory(total: u64, page: u64, pages: Pages) -> u64 {
    let of_apps = pages.internal.saturating_sub(pages.purgeable);
    let used = of_apps + pages.wired + pages.compressor;
    total.saturating_sub(used.saturating_mul(page))
}

/// In percent of the whole computer. `ticks` is the CPU time that passed, in the unit
/// of this Mac, of which one is `numer / denom` nanoseconds.
pub fn cpu_percent(ticks: u64, (numer, denom): (u32, u32), passed: f64, cores: usize) -> f64 {
    if passed <= 0. || cores == 0 || denom == 0 {
        return 0.;
    }
    let nanoseconds = ticks as f64 * f64::from(numer) / f64::from(denom);
    (nanoseconds / 1e9 / passed / cores as f64 * 100.).clamp(0., 100.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_roblox_itself_is_roblox() {
        let is_client = |path: &str| is_program(Path::new(path), "RobloxPlayer");
        assert!(is_client(
            "/Applications/Roblox.app/Contents/MacOS/RobloxPlayer"
        ));
        assert!(is_client(
            "/Users/somebody/Applications/RobloxPlayer.app/Contents/MacOS/RobloxPlayer"
        ));
        for other in [
            "/Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio",
            "/Applications/Roblox.app/Contents/MacOS/RobloxCrashHandler",
            "/Applications/Other.app/Contents/MacOS/RobloxPlayer",
            "/tmp/RobloxPlayer",
            "",
        ] {
            assert!(!is_client(other), "{other}");
        }
    }

    #[test]
    fn keys_have_the_codes_of_apple() {
        // From HIToolbox/Events.h.
        for (key, code) in [
            (Key::Letter('a'), 0),
            (Key::Letter('z'), 6),
            (Key::Letter('b'), 11),
            (Key::Letter('q'), 12),
            (Key::Letter('w'), 13),
            (Key::Letter('e'), 14),
            (Key::Letter('y'), 16),
            (Key::Letter('t'), 17),
            (Key::Letter('o'), 31),
            (Key::Letter('u'), 32),
            (Key::Letter('i'), 34),
            (Key::Letter('p'), 35),
            (Key::Letter('l'), 37),
            (Key::Letter('j'), 38),
            (Key::Letter('k'), 40),
            (Key::Letter('n'), 45),
            (Key::Letter('m'), 46),
            (Key::Digit('1'), 18),
            (Key::Digit('5'), 23),
            (Key::Digit('6'), 22),
            (Key::Digit('7'), 26),
            (Key::Digit('8'), 28),
            (Key::Digit('9'), 25),
            (Key::Digit('0'), 29),
            (Key::F(1), 122),
            (Key::F(12), 111),
            (Key::Space, 49),
        ] {
            assert_eq!(codes(key), [code], "{key:?}");
        }
        assert_eq!(codes(Key::LeftThenRight), [123, 124]);
        assert!(codes(Key::Letter(' ')).is_empty());
        assert!(codes(Key::F(0)).is_empty() && codes(Key::F(13)).is_empty());
    }

    #[test]
    fn every_key_an_automation_can_have_has_its_own_code() {
        let letters = ('a'..='z').map(Key::Letter);
        let digits = ('0'..='9').map(Key::Digit);
        let mut all: Vec<u16> = letters
            .chain(digits)
            .chain((1..=12).map(Key::F))
            .flat_map(codes)
            .collect();
        assert_eq!(all.len(), 26 + 10 + 12);
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 26 + 10 + 12);
    }

    #[test]
    fn a_spot_is_below_the_title_bar_and_grows_with_the_window() {
        let window = |width, height| Area {
            x: 100.,
            y: 50.,
            width,
            height,
        };
        let spot = Spot { x: 0, y: 0 };
        assert_eq!(point_of(spot, window(800., 658.), 28.), (100.5, 78.5));
        assert_eq!(point_of(spot, window(1600., 1288.), 28.), (101., 79.));
        let last = Spot {
            x: INSIDE.0 - 1,
            y: INSIDE.1 - 1,
        };
        let (x, y) = point_of(last, window(800., 658.), 28.);
        assert!(x < 900. && y < 708., "{x} {y}");
    }

    #[test]
    fn a_picture_loses_its_title_bar_and_the_ends_of_its_rows() {
        // Two pixels wide and three high, with four bytes too many in every row.
        let row = |n: u8| [n, n, n, 0, n, n, n, 0, 9, 9, 9, 9];
        let bytes = [row(1), row(2), row(3)].concat();
        let picture = without_title_bar(&bytes, 12, (2, 3), 1).unwrap();
        assert_eq!((picture.width, picture.height), (2, 2));
        assert_eq!(
            picture.bgra,
            [2, 2, 2, 255, 2, 2, 2, 255, 3, 3, 3, 255, 3, 3, 3, 255]
        );
        assert!(without_title_bar(&bytes, 12, (2, 4), 1).is_none());
        assert!(without_title_bar(&bytes, 12, (2, 3), 3).is_none());
        assert!(without_title_bar(&bytes, 4, (2, 3), 1).is_none());
    }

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

    #[test]
    fn memory_of_files_is_free() {
        let pages = Pages {
            internal: 100,
            purgeable: 10,
            wired: 20,
            compressor: 30,
        };
        assert_eq!(free_memory(1000 * 16, 16, pages), (1000 - 140) * 16);
        assert_eq!(free_memory(16, 16, pages), 0);
        let odd = Pages {
            purgeable: 200,
            ..pages
        };
        assert_eq!(free_memory(1000, 1, odd), 950);
    }

    #[test]
    fn cpu_is_part_of_the_whole_mac() {
        // An Apple chip counts in steps of 125 / 3 ns: 24 million are a second.
        assert_eq!(cpu_percent(24_000_000, (125, 3), 1., 10), 10.);
        // One from Intel in nanoseconds.
        assert_eq!(cpu_percent(500_000_000, (1, 1), 1., 4), 12.5);
        assert_eq!(cpu_percent(u64::MAX, (1, 1), 1., 4), 100.);
        assert_eq!(cpu_percent(1, (1, 1), 0., 4), 0.);
    }
}
