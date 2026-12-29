//! How long programs have used the graphics chip. Every program that draws has entries
//! below that of the chip in the list of devices, which any app may read. It is also
//! where Activity Monitor and tools like nvtop look.

use std::collections::HashMap;
use std::ffi::{CStr, c_char};
use std::ptr::NonNull;

use objc2_core_foundation::{
    CFAllocator, CFArray, CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
};

use super::plain::pid_of;

/// The kind that the graphics chips of all makers belong to.
const CHIPS: &CStr = c"IOAccelerator";
const PLANE: &CStr = c"IOService";
/// `pid 123, RobloxPlayer`.
const CREATOR: &str = "IOUserClientCreator";
/// In nanoseconds. Some systems have it in the entry itself, others for each way of
/// drawing in a list.
const TIME: &str = "accumulatedGPUTime";
const LIST: &str = "AppUsage";
/// Longer names don't fit into a question.
const LONGEST_NAME: usize = 128;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> Option<NonNull<CFMutableDictionary>>;
    fn IOServiceGetMatchingServices(
        main_port: u32,
        matching: Option<NonNull<CFMutableDictionary>>,
        found: *mut u32,
    ) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IORegistryEntryGetChildIterator(entry: u32, plane: *const c_char, found: *mut u32) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: &CFString,
        allocator: Option<&CFAllocator>,
        options: u32,
    ) -> Option<NonNull<CFType>>;
    fn IOObjectRelease(object: u32) -> i32;
}

/// An entry of that list, or several to go through. Given back in the end.
struct Entry(u32);

impl Drop for Entry {
    fn drop(&mut self) {
        // SAFETY: it is only given back here.
        unsafe { IOObjectRelease(self.0) };
    }
}

impl Iterator for Entry {
    type Item = Entry;

    fn next(&mut self) -> Option<Entry> {
        // SAFETY: only asked of those that go through several.
        let next = unsafe { IOIteratorNext(self.0) };
        (next != 0).then_some(Entry(next))
    }
}

/// The nanoseconds of every program that draws, by its process id. None if this Mac
/// doesn't tell.
pub fn times() -> Option<HashMap<u32, u64>> {
    let mut times: HashMap<u32, u64> = HashMap::new();
    for program in chips()?.filter_map(|chip| below(&chip)).flatten() {
        let creator = property(&program, CREATOR).and_then(|it| it.downcast::<CFString>().ok());
        let pid = creator.and_then(|creator| pid_of(&creator.to_string()));
        if let (Some(pid), Some(time)) = (pid, time_of(&program)) {
            let all = times.entry(pid).or_default();
            *all = all.saturating_add(time);
        }
    }
    // The desktop itself always draws.
    (!times.is_empty()).then_some(times)
}

fn chips() -> Option<Entry> {
    let mut found = 0;
    // SAFETY: the name is a text with an end, and the question is used up by asking it.
    let asked = unsafe {
        let matching = IOServiceMatching(CHIPS.as_ptr());
        IOServiceGetMatchingServices(0, matching, &mut found)
    };
    (asked == 0 && found != 0).then_some(Entry(found))
}

fn below(entry: &Entry) -> Option<Entry> {
    // It may read all of it.
    let mut plane = [0; LONGEST_NAME];
    for (to, from) in plane.iter_mut().zip(PLANE.to_bytes()) {
        *to = *from as c_char;
    }
    let mut found = 0;
    // SAFETY: both outlive the call.
    let asked = unsafe { IORegistryEntryGetChildIterator(entry.0, plane.as_ptr(), &mut found) };
    (asked == 0 && found != 0).then_some(Entry(found))
}

fn property(entry: &Entry, name: &str) -> Option<CFRetained<CFType>> {
    let name = CFString::from_str(name);
    // SAFETY: what it gives belongs to who asked.
    unsafe {
        let found = IORegistryEntryCreateCFProperty(entry.0, &name, None, 0)?;
        Some(CFRetained::from_raw(found))
    }
}

fn time_of(program: &Entry) -> Option<u64> {
    if let Some(time) = property(program, TIME) {
        return number(&time);
    }
    let list = property(program, LIST)?.downcast::<CFArray>().ok()?;
    // SAFETY: everything in such a list is an object.
    let list = unsafe { list.cast_unchecked::<CFType>() };
    let name = CFString::from_str(TIME);
    let time = |one: CFRetained<CFType>| {
        let one = one.downcast::<CFDictionary>().ok()?;
        // SAFETY: they have names, and all they stand for is an object.
        let one = unsafe { one.cast_unchecked::<CFString, CFType>() };
        number(&*one.get(&name)?)
    };
    Some(list.iter().filter_map(time).fold(0, u64::saturating_add))
}

fn number(value: &CFType) -> Option<u64> {
    value.downcast_ref::<CFNumber>()?.as_i64()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asking_works_also_on_a_mac_without_a_graphics_chip() {
        for _ in 0..3 {
            let times = times();
            assert!(times.is_none_or(|times| times.keys().all(|&pid| pid > 0)));
        }
    }
}
