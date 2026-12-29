//! The saved logins are encrypted with a random key, which is only in the Keychain of
//! this person. So macOS asks for a password once at most, and not for every account.
//! Without the key nothing is read or saved: there is no other way.

use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::platform::unix::sealed::{self, Key};

static KEY: Mutex<State> = Mutex::new(State::Unknown);

#[derive(Clone, Copy)]
enum State {
    Unknown,
    Known(Key),
    /// The person said no, or the Keychain is broken. It isn't asked again until the
    /// next start, or a question would come for every account.
    Refused,
}

/// Has to come before the others, because macOS may ask the person meanwhile. Blocks
/// until that is answered. With `make` there is a key afterwards if there was none.
pub fn unlock(make: bool, _has_logins: bool) {
    let mut state = state();
    if !matches!(*state, State::Unknown) {
        return;
    }
    match keychain::read() {
        Ok(Some(key)) => *state = State::Known(key),
        // Never in place of one that is there and only can't be read: what it has
        // encrypted would be lost.
        Ok(None) if make => *state = keychain::create().map_or(State::Refused, State::Known),
        Ok(None) => {}
        Err(_) => *state = State::Refused,
    }
}

/// Whether the logins are there but can't be read now. They are not lost then.
pub fn is_locked() -> bool {
    matches!(*state(), State::Refused)
}

pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    sealed::seal(&key()?, plain)
}

pub fn unprotect(encrypted: &[u8]) -> io::Result<Vec<u8>> {
    sealed::open(&key()?, encrypted)
}

fn state() -> MutexGuard<'static, State> {
    KEY.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key() -> io::Result<Key> {
    match *state() {
        State::Known(key) => Ok(key),
        _ => Err(io::Error::other("the Keychain didn't give the key")),
    }
}

/// Tests never touch the Keychain of whoever runs them.
#[cfg(test)]
mod keychain {
    use super::{Key, io, sealed};

    pub fn read() -> io::Result<Option<Key>> {
        Ok(Some([7; sealed::KEY_LENGTH]))
    }

    pub fn create() -> io::Result<Key> {
        Ok([7; sealed::KEY_LENGTH])
    }
}

#[cfg(not(test))]
mod keychain {
    use security_framework::passwords::{generic_password, set_generic_password_options};
    use security_framework::passwords_options::PasswordOptions;

    use super::{Key, io, sealed};
    use crate::IDENTIFIER;

    const ACCOUNT: &str = "Saved logins";
    /// `errSecItemNotFound`: there is no key yet.
    const NOT_FOUND: i32 = -25300;

    /// None if there is no key yet.
    pub fn read() -> io::Result<Option<Key>> {
        match generic_password(entry()) {
            Ok(key) => key
                .try_into()
                .map(Some)
                .map_err(|_| io::Error::other("the key in the Keychain is broken")),
            Err(error) if error.code() == NOT_FOUND => Ok(None),
            Err(error) => Err(io::Error::other(error)),
        }
    }

    /// Only counts if it can be read again.
    pub fn create() -> io::Result<Key> {
        let key = sealed::new_key();
        let mut entry = entry();
        entry.set_label("Tandem Launcher");
        entry.set_description("Key for saved Roblox logins");
        set_generic_password_options(&key, entry).map_err(io::Error::other)?;
        let saved = read()?.filter(|saved| *saved == key);
        saved.ok_or_else(|| io::Error::other("the Keychain didn't keep the key"))
    }

    fn entry() -> PasswordOptions {
        PasswordOptions::new_generic_password(IDENTIFIER, ACCOUNT)
    }
}
