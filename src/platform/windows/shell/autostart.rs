//! Starting with Windows, through the usual place in the registry. The name and
//! the values are those that versions before 0.7 used too.

use std::env;
use std::ffi::c_void;

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_BINARY, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

use super::wide;

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// Here Task Manager notes what a person switched off there.
const APPROVED: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const NAME: PCWSTR = w!("Tandem Launcher");

pub fn is_on() -> bool {
    is_there(NAME)
}

/// False if it didn't work.
pub fn set(on: bool) -> bool {
    if on {
        switch_on(NAME)
    } else {
        switch_off(NAME)
    }
}

fn is_there(name: PCWSTR) -> bool {
    let mut size = 0;
    // SAFETY: only asks for the size, which outlives the call.
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    found.is_ok() && is_approved(approval(name).as_deref())
}

fn switch_on(name: PCWSTR) -> bool {
    let Ok(program) = env::current_exe() else {
        return false;
    };
    let command = wide(&format!("\"{}\"", program.display()));
    // SAFETY: both values are read only during the calls, and the sizes are theirs.
    unsafe {
        let written = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            name,
            REG_SZ.0,
            Some(command.as_ptr().cast::<c_void>()),
            size_of_val(command.as_slice()) as u32,
        );
        if approval(name).is_some() {
            let yes = [2_u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                APPROVED,
                name,
                REG_BINARY.0,
                Some(yes.as_ptr().cast::<c_void>()),
                yes.len() as u32,
            );
        }
        written.is_ok()
    }
}

fn switch_off(name: PCWSTR) -> bool {
    // SAFETY: the texts outlive the call.
    let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, name) };
    result.is_ok() || result == ERROR_FILE_NOT_FOUND
}

fn approval(name: PCWSTR) -> Option<Vec<u8>> {
    let mut value = [0_u8; 64];
    let mut size = value.len() as u32;
    // SAFETY: `value` has room for `size` bytes, and both outlive the call.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED,
            name,
            RRF_RT_REG_BINARY,
            None,
            Some(value.as_mut_ptr().cast::<c_void>()),
            Some(&mut size),
        )
    };
    result.is_ok().then(|| value[..size as usize].to_vec())
}

/// Switched off, the last eight bytes say when that was.
fn is_approved(value: Option<&[u8]>) -> bool {
    value
        .and_then(|value| value.last_chunk::<8>())
        .is_none_or(|when| *when == [0; 8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_manager_can_have_switched_it_off() {
        assert!(is_approved(None));
        assert!(is_approved(Some(&[])));
        assert!(is_approved(Some(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(!is_approved(Some(&[3, 0, 0, 0, 9, 8, 7, 6, 5, 4, 3, 2])));
    }

    /// What Windows starts, exactly as it is written there.
    fn command(name: PCWSTR) -> String {
        let mut text = [0_u16; 1024];
        let mut size = size_of_val(&text) as u32;
        // SAFETY: `text` has room for `size` bytes, and both outlive the call.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                name,
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast::<c_void>()),
                Some(&mut size),
            )
        };
        assert!(result.is_ok());
        String::from_utf16_lossy(&text[..size as usize / 2 - 1])
    }

    #[test]
    #[ignore = "writes to the registry, under a name of its own"]
    fn windows_starts_exactly_this_program() {
        const NAME: PCWSTR = w!("Tandem Launcher Test");
        assert!(!is_there(NAME));
        assert!(switch_on(NAME));
        assert!(is_there(NAME));
        let program = env::current_exe().unwrap();
        assert_eq!(command(NAME), format!("\"{}\"", program.display()));

        // As Task Manager switches it off.
        let off = [3_u8, 0, 0, 0, 9, 8, 7, 6, 5, 4, 3, 2];
        // SAFETY: the value is read only during the call, and the size is its own.
        let noted = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                APPROVED,
                NAME,
                REG_BINARY.0,
                Some(off.as_ptr().cast::<c_void>()),
                off.len() as u32,
            )
        };
        assert!(noted.is_ok());
        assert!(!is_there(NAME));
        assert!(switch_on(NAME));
        assert!(is_there(NAME));

        assert!(switch_off(NAME));
        assert!(!is_there(NAME));
        assert!(switch_off(NAME));
        // SAFETY: both texts are static.
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, NAME) };
        assert!(approval(NAME).is_none());
    }
}
