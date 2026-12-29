//! The time on the person's clock.

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

/// Hour, minute and second there, from year, month, day, hour, minute and second in
/// UTC. None if there is no such time.
pub fn local(utc: [u16; 6]) -> Option<[u16; 3]> {
    let [year, month, day, hour, minute, second] = utc;
    let utc = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDayOfWeek: 0,
        wDay: day,
        wHour: hour,
        wMinute: minute,
        wSecond: second,
        wMilliseconds: 0,
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: both are there while the call runs.
    unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.ok()?;
    Some([local.wHour, local.wMinute, local.wSecond])
}
