//! Encrypts the saved logins with a key that only the Keychain has.

use std::io;

use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

pub const KEY_LENGTH: usize = 32;
pub type Key = [u8; KEY_LENGTH];

/// Comes first, so that another way can follow one day.
const VERSION: u8 = 1;
const NONCE_LENGTH: usize = 24;
/// Nothing else that this key may encrypt one day can be taken for a login.
const PURPOSE: &[u8] = b"tandem-launcher login";

pub fn new_key() -> Key {
    XChaCha20Poly1305::generate_key(&mut OsRng).into()
}

pub fn seal(key: &Key, plain: &[u8]) -> io::Result<Vec<u8>> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let payload = Payload {
        msg: plain,
        aad: PURPOSE,
    };
    let sealed = XChaCha20Poly1305::new(key.into())
        .encrypt(&nonce, payload)
        .map_err(|_| io::Error::other("it couldn't be encrypted"))?;
    let mut bytes = Vec::with_capacity(1 + NONCE_LENGTH + sealed.len());
    bytes.push(VERSION);
    bytes.extend_from_slice(&nonce);
    bytes.extend_from_slice(&sealed);
    Ok(bytes)
}

/// Fails if it was changed or belongs to another key.
pub fn open(key: &Key, bytes: &[u8]) -> io::Result<Vec<u8>> {
    let broken = || io::Error::new(io::ErrorKind::InvalidData, "it can't be decrypted");
    let (version, rest) = bytes.split_first().ok_or_else(broken)?;
    if *version != VERSION || rest.len() < NONCE_LENGTH {
        return Err(broken());
    }
    let (nonce, sealed) = rest.split_at(NONCE_LENGTH);
    let payload = Payload {
        msg: sealed,
        aad: PURPOSE,
    };
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), payload)
        .map_err(|_| broken())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_key_opens_it() {
        let (key, other) = (new_key(), new_key());
        assert_ne!(key, other);
        let sealed = seal(&key, b"a login").unwrap();
        assert!(!sealed.windows(7).any(|part| part == b"a login"));
        assert_eq!(open(&key, &sealed).unwrap(), b"a login");
        assert!(open(&other, &sealed).is_err());
        // The same login never looks the same.
        assert_ne!(sealed, seal(&key, b"a login").unwrap());
    }

    #[test]
    fn what_was_changed_is_refused() {
        let key = new_key();
        let sealed = seal(&key, b"a login").unwrap();
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert!(open(&key, &changed).is_err(), "byte {at}");
        }
        for length in 0..sealed.len() {
            assert!(open(&key, &sealed[..length]).is_err(), "{length} bytes");
        }
    }
}
