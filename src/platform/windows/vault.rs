//! Encrypts what only this person may read.

use std::{io, ptr, slice};

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

/// Windows never asks the person, so there is nothing to do first.
pub fn unlock(_make: bool, _has_logins: bool) {}

/// Whether the logins are there but can't be read now.
pub fn is_locked() -> bool {
    false
}

/// Encrypts with DPAPI: only this Windows user can decrypt the result.
pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    let input = blob(plain)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points into `plain`, which outlives the call, and DPAPI
    // only reads it. `output` is taken only after success.
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(io::Error::other)?;
        Ok(take(output))
    }
}

pub fn unprotect(encrypted: &[u8]) -> io::Result<Vec<u8>> {
    let input = blob(encrypted)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `protect`.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(io::Error::other)?;
        Ok(take(output))
    }
}

fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(io::Error::other)?,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

/// Copies what DPAPI returned, wipes its buffer and frees it.
///
/// # Safety
/// `output` must come from a successful DPAPI call and not be used afterwards.
unsafe fn take(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let length = output.cbData as usize;
    // SAFETY: DPAPI allocated `length` bytes at `pbData` with LocalAlloc.
    unsafe {
        let bytes = slice::from_raw_parts(output.pbData, length).to_vec();
        ptr::write_bytes(output.pbData, 0, length);
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        bytes
    }
}
