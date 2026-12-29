//! The time on the person's clock.

use std::mem;

/// Hour, minute and second there, from year, month, day, hour, minute and second in
/// UTC. None if there is no such time.
pub fn local(utc: [u16; 6]) -> Option<[u16; 3]> {
    let [year, month, day, hour, minute, second] = utc;
    let fits = (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    if !fits {
        return None;
    }
    // SAFETY: both are plain numbers and a pointer that may be null, and they are
    // there while the calls run.
    unsafe {
        let mut time: libc::tm = mem::zeroed();
        time.tm_year = i32::from(year) - 1900;
        time.tm_mon = i32::from(month) - 1;
        time.tm_mday = day.into();
        time.tm_hour = hour.into();
        time.tm_min = minute.into();
        time.tm_sec = second.into();
        let moment = libc::timegm(&mut time);
        let mut local: libc::tm = mem::zeroed();
        if libc::localtime_r(&moment, &mut local).is_null() {
            return None;
        }
        let number = |one: i32| u16::try_from(one).ok();
        Some([
            number(local.tm_hour)?,
            number(local.tm_min)?,
            number(local.tm_sec)?,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_and_seconds_stay_and_nonsense_is_none() {
        // Every time zone is a multiple of 15 minutes away.
        let [_, minute, second] = local([2026, 12, 16, 17, 44, 37]).unwrap();
        assert_eq!((minute % 15, second), (44 % 15, 37));
        assert_eq!(local([2026, 13, 1, 0, 0, 0]), None);
        assert_eq!(local([2026, 1, 1, 24, 0, 0]), None);
    }
}
