//! The saved logins are encrypted with a random key, which is only in the keyring of
//! this person: the Secret Service of GNOME, KDE or KeePassXC. Without the key nothing
//! is read or saved. There is no other way, and above all no file with the key in it.

use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::platform::unix::sealed::{self, Key};

static KEY: Mutex<State> = Mutex::new(State::Unknown);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Unknown,
    Known(Key),
    /// There are logins, but this keyring has no key for them: it is another one than
    /// the last time, or it was emptied.
    Missing,
    /// The person said no, or there is no keyring. It isn't asked again until the next
    /// start, or a question would come for every account.
    Refused,
}

/// Has to come before the others, because the keyring may ask the person for its
/// password meanwhile. Blocks until that is answered. With `make` there is a key
/// afterwards if there was none. But never while there are saved logins: they need the
/// one they were saved with. Who has lost that removes the accounts to start over.
pub fn unlock(make: bool, has_logins: bool) {
    let mut state = state();
    *state = unlocked(*state, make, has_logins, keyring::read, keyring::create);
}

fn unlocked(
    now: State,
    make: bool,
    has_logins: bool,
    read: impl FnOnce() -> io::Result<Option<Key>>,
    create: impl FnOnce() -> io::Result<Key>,
) -> State {
    match now {
        State::Known(_) | State::Refused => return now,
        State::Missing if has_logins => return now,
        State::Missing | State::Unknown => {}
    }
    match read() {
        Ok(Some(key)) => State::Known(key),
        Ok(None) if has_logins => State::Missing,
        // Never in place of one that is there and only can't be read: what it has
        // encrypted would be lost.
        Ok(None) if make => create().map_or(State::Refused, State::Known),
        Ok(None) => State::Unknown,
        Err(_) => State::Refused,
    }
}

/// Whether the logins are there but can't be read now. They are not lost then.
pub fn is_locked() -> bool {
    matches!(*state(), State::Refused | State::Missing)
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
        _ => Err(io::Error::other("the keyring didn't give the key")),
    }
}

/// Tests never touch the keyring of whoever runs them, but for the one that is only for
/// that.
#[cfg(test)]
mod keyring {
    use super::{Key, io, sealed};

    pub fn read() -> io::Result<Option<Key>> {
        Ok(Some([7; sealed::KEY_LENGTH]))
    }

    pub fn create() -> io::Result<Key> {
        Ok([7; sealed::KEY_LENGTH])
    }
}

#[cfg(not(test))]
use service as keyring;

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Key = [1; sealed::KEY_LENGTH];
    const NEW: Key = [2; sealed::KEY_LENGTH];

    fn after(now: State, make: bool, has_logins: bool, read: io::Result<Option<Key>>) -> State {
        unlocked(now, make, has_logins, || read, || Ok(NEW))
    }

    #[test]
    fn a_new_key_never_takes_the_place_of_a_lost_one() {
        for make in [false, true] {
            let missing = after(State::Unknown, make, true, Ok(None));
            assert_eq!(missing, State::Missing);
            // It isn't asked again for every account.
            assert_eq!(after(missing, make, true, Ok(Some(KEY))), State::Missing);
        }
        // All accounts were removed.
        assert_eq!(
            after(State::Missing, false, false, Ok(None)),
            State::Unknown
        );
        assert_eq!(
            after(State::Missing, true, false, Ok(None)),
            State::Known(NEW)
        );
    }

    #[test]
    fn a_key_is_only_made_for_the_first_login() {
        assert_eq!(
            after(State::Unknown, false, false, Ok(None)),
            State::Unknown
        );
        assert_eq!(
            after(State::Unknown, true, false, Ok(None)),
            State::Known(NEW)
        );
        for make in [false, true] {
            let known = after(State::Unknown, make, true, Ok(Some(KEY)));
            assert_eq!(known, State::Known(KEY));
            let refused = after(State::Unknown, make, false, Err(io::Error::other("no")));
            assert_eq!(refused, State::Refused);
            assert_eq!(after(refused, make, false, Ok(None)), State::Refused);
        }
    }
}

#[cfg_attr(test, allow(dead_code))]
mod service {
    use std::collections::HashMap;

    use futures_lite::future::block_on;
    use oo7::dbus::{Collection, Error, Item, Service};

    use super::{Key, io, sealed};
    use crate::IDENTIFIER;

    const LABEL: &str = "Tandem Launcher: key for saved Roblox logins";

    /// None if there is no key yet.
    pub fn read() -> io::Result<Option<Key>> {
        block_on(async {
            let service = Service::new().await.map_err(failed)?;
            // One that was never made has no key. Only `create` makes it.
            let default = service.with_alias("default").await.map_err(failed)?;
            match default {
                Some(keyring) => key_in(&keyring).await,
                None => Ok(None),
            }
        })
    }

    /// Only counts if it can be read again.
    pub fn create() -> io::Result<Key> {
        let key = sealed::new_key();
        block_on(async {
            let service = Service::new().await.map_err(failed)?;
            let keyring = service.default_collection().await.map_err(failed)?;
            open(&keyring).await?;
            keyring
                .create_item(LABEL, &names(), &key, false, None)
                .await
                .map_err(failed)?;
            let saved = key_in(&keyring).await?.filter(|saved| *saved == key);
            saved.ok_or_else(|| io::Error::other("the keyring didn't keep the key"))
        })
    }

    async fn key_in(keyring: &Collection) -> io::Result<Option<Key>> {
        // A locked one may not tell what is in it.
        open(keyring).await?;
        let items: Vec<Item> = keyring.search_items(&names()).await.map_err(failed)?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        if item.is_locked().await.map_err(failed)? {
            item.unlock(None).await.map_err(failed)?;
        }
        let secret = item.secret().await.map_err(failed)?;
        let key = secret.as_bytes().try_into();
        key.map(Some)
            .map_err(|_| io::Error::other("the key in the keyring is broken"))
    }

    /// The keyring asks the person for its password if it has to.
    async fn open(keyring: &Collection) -> io::Result<()> {
        if keyring.is_locked().await.map_err(failed)? {
            keyring.unlock(None).await.map_err(failed)?;
        }
        match keyring.is_locked().await.map_err(failed)? {
            true => Err(io::Error::other("the keyring stays locked")),
            false => Ok(()),
        }
    }

    fn names() -> HashMap<&'static str, &'static str> {
        HashMap::from([("application", IDENTIFIER), ("use", "saved logins")])
    }

    fn failed(error: Error) -> io::Error {
        io::Error::other(error)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Run it with a session bus and a keyring only for that: it leaves a key there.
        #[test]
        #[ignore = "needs a keyring of its own"]
        fn a_real_keyring_keeps_the_key() {
            assert_eq!(read().unwrap(), None);
            let key = create().unwrap();
            assert_eq!(read().unwrap(), Some(key));
        }

        #[test]
        #[ignore = "needs a session without a keyring"]
        fn without_a_keyring_there_is_an_error_and_not_no_key() {
            assert!(read().is_err());
            assert!(create().is_err());
        }
    }
}
