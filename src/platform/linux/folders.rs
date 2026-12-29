//! Where things are, as the XDG folders say.

use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::IDENTIFIER;

/// Where apps save their things.
pub fn data() -> PathBuf {
    chosen(env::var_os("XDG_DATA_HOME")).unwrap_or_else(|| own().join(".local/share"))
}

/// Where apps save their settings.
pub(super) fn config() -> PathBuf {
    chosen(env::var_os("XDG_CONFIG_HOME")).unwrap_or_else(|| own().join(".config"))
}

/// The person's own folder.
pub fn home() -> Option<String> {
    env::home_dir()?.into_os_string().into_string().ok()
}

pub(super) fn own() -> PathBuf {
    env::home_dir().expect("Linux gives everyone a folder")
}

/// Only for as long as the person is logged in.
pub(super) fn running() -> Option<PathBuf> {
    chosen(env::var_os("XDG_RUNTIME_DIR"))
}

/// No client shares its files with another one, so there is nothing here. See
/// `OWN_FILES`.
pub fn roblox() -> PathBuf {
    data().join(IDENTIFIER).join("no-shared-roblox")
}

pub fn roblox_logs() -> PathBuf {
    roblox().join("logs")
}

/// Whatever isn't a whole path has to be ignored.
fn chosen(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_path_counts() {
        assert_eq!(chosen(None), None);
        assert_eq!(chosen(Some("".into())), None);
        assert_eq!(chosen(Some("share".into())), None);
        assert_eq!(chosen(Some("/share".into())), Some("/share".into()));
    }
}
