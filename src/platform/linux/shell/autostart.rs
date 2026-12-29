//! Opening at login, through the usual folder of the desktop. A person can also switch
//! it off in the settings of their desktop, which notes that in the same file.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use crate::IDENTIFIER;
use crate::platform::folders;

/// With one of these it is switched off.
const OFF: [&str; 2] = ["Hidden=true", "X-GNOME-Autostart-enabled=false"];

pub fn is_on() -> bool {
    program().is_some_and(|program| is_on_in(&file(), &program))
}

/// False if it didn't work.
pub fn set(on: bool) -> bool {
    let Some(program) = program() else {
        return false;
    };
    set_in(&file(), &program, on).is_ok() && is_on() == on
}

fn file() -> PathBuf {
    let folder = folders::config().join("autostart");
    folder.join(format!("{IDENTIFIER}.desktop"))
}

/// What a person opens. An AppImage is only unpacked as long as it runs, so it tells
/// where the file itself is.
fn program() -> Option<PathBuf> {
    let image = env::var_os("APPIMAGE").map(PathBuf::from);
    image
        .filter(|image| image.is_absolute() && image.is_file())
        .or_else(|| env::current_exe().ok())
}

/// Not if it opens a program that has another place by now: that one wouldn't open.
fn is_on_in(file: &Path, program: &Path) -> bool {
    let Ok(text) = fs::read_to_string(file) else {
        return false;
    };
    let exec = format!("Exec={}", quoted(program));
    text.lines().any(|line| line == exec) && !text.lines().any(|line| OFF.contains(&line.trim()))
}

fn set_in(file: &Path, program: &Path, on: bool) -> io::Result<()> {
    if !on {
        return match fs::remove_file(file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let exec = quoted(program);
    // If the app was removed, nobody asks for it at every login.
    let path = program.to_string_lossy().replace('\\', r"\\");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Tandem Launcher\nIcon={IDENTIFIER}\n\
         TryExec={path}\nExec={exec}\nTerminal=false\n"
    );
    fs::write(file, text)
}

/// As the rules for such files want it: once for the command, and once more for the
/// file.
fn quoted(program: &Path) -> String {
    let mut quoted = String::from('"');
    for one in program.to_string_lossy().chars() {
        match one {
            '"' | '`' | '$' => quoted.extend(['\\', '\\', one]),
            '\\' => quoted.push_str(r"\\\\"),
            '%' => quoted.push_str("%%"),
            one => quoted.push(one),
        }
    }
    quoted + "\""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_can_be_switched_on_and_off() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("autostart/app.desktop");
        let program = Path::new("/opt/my apps/tandem");
        assert!(!is_on_in(&file, program));
        set_in(&file, program, true).unwrap();
        assert!(is_on_in(&file, program));
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\nTryExec=/opt/my apps/tandem\nExec=\"/opt/my apps/tandem\"\n"));
        // It was moved, or the desktop has switched it off.
        assert!(!is_on_in(&file, Path::new("/opt/tandem")));
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text + "X-GNOME-Autostart-enabled=false\n").unwrap();
        assert!(!is_on_in(&file, program));
        set_in(&file, program, true).unwrap();
        assert!(is_on_in(&file, program));
        set_in(&file, program, false).unwrap();
        set_in(&file, program, false).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn a_path_can_have_anything_in_it() {
        let quoted = |path: &str| quoted(Path::new(path));
        assert_eq!(quoted("/a b/c"), "\"/a b/c\"");
        assert_eq!(quoted("/100%/$x"), r#""/100%%/\\$x""#);
        assert_eq!(quoted(r"/a\b"), r#""/a\\\\b""#);
    }
}
