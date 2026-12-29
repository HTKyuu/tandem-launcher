//! A network of its own for a client, so that a second one can take the same port. The
//! program `pasta` leads what goes out of it on to the network of the computer, without
//! any rights of an administrator.

use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::flatpak::{find_program, sandboxes};
use crate::platform::starting::StartError;

const PASTA: &str = "pasta";
const TUN: &str = "/dev/net/tun";
/// Where the system answers which address a name has.
const RESOLVER: &str = "/run/systemd/resolve/io.systemd.Resolve";
const WITHIN: Duration = Duration::from_secs(5);
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// `NS_GET_USERNS` of Linux: to whom a namespace belongs.
const OWNER_OF: libc::Ioctl = 0xb701;

const NO_PASTA: &str = "Install the package passt to open more than one account with Sober.";
const NO_TUN: &str = "Several Sobers need the kernel module tun. Run: sudo modprobe tun";
const NO_NETWORK: &str = "Sober got no network of its own for {name}.";

/// Waits up to ten seconds until there is a network, then becomes the program.
const WAIT: &str = r#"i=0
while [ $i -lt 100 ]; do
  n=0
  while read -r _; do n=$((n + 1)); done < /proc/net/route
  [ $n -gt 1 ] && exec "$0" "$@"
  sleep 0.1
  i=$((i + 1))
done
exit 1"#;

/// Who makes the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    /// The launcher, around all of Flatpak. Then the sandbox itself stays as it is.
    Around,
    /// Flatpak, where the system lets nobody else.
    Inside,
}

/// Why no client can get one. None if it can.
pub(super) fn missing() -> Option<&'static str> {
    if find_program(PASTA).is_none() {
        return Some(NO_PASTA);
    }
    let tun = File::options().read(true).write(true).open(TUN);
    tun.is_err().then_some(NO_TUN)
}

impl Way {
    pub fn find() -> Result<Way, StartError> {
        match missing() {
            Some(reason) => Err(StartError::Because(reason)),
            None if around_works() => Ok(Way::Around),
            None => Ok(Way::Inside),
        }
    }

    /// Makes `command`, which is `flatpak run` with its options, open the `app` in a
    /// network that `connect` still has to connect. The arguments of the app are still
    /// to come. `program` is what the app starts inside.
    pub fn around(self, mut command: Command, app: &str, program: &str) -> Command {
        match self {
            Way::Around => {
                command.arg(app);
                let mut around = Command::new("unshare");
                around
                    .args(["--user", "--map-current-user", "--net", "--"])
                    .args(["sh", "-c", WAIT])
                    .arg(command.get_program())
                    .args(command.get_args());
                around
            }
            Way::Inside => {
                command.arg("--unshare=network");
                if Path::new(RESOLVER).exists() {
                    command.arg(format!("--filesystem={RESOLVER}"));
                }
                command.args(["--command=sh", app, "-c", WAIT, program]);
                command
            }
        }
    }

    /// Connects the network of what was just started. Blocks until it works.
    pub fn connect(self, started: u32) -> Result<Network, StartError> {
        let failed = StartError::Because(NO_NETWORK);
        let inside = wait(|| match self {
            Way::Around => has_own_network(started).then_some(started),
            Way::Inside => {
                let all = sandboxes();
                let its = all.iter().find(|one| one.pid == started)?;
                its.inside.filter(|&pid| has_own_network(pid))
            }
        });
        let pid = inside.ok_or(failed)?;
        let network = Network::connect(pid).map_err(|_| failed)?;
        // Until then the program inside waits too.
        let route = format!("/proc/{pid}/net/route");
        let is_there = || fs::read_to_string(&route).is_ok_and(|text| text.lines().count() > 1);
        wait(|| is_there().then_some(())).ok_or(failed)?;
        Ok(network)
    }
}

/// Ends when it is dropped.
pub(super) struct Network(Child);

impl Network {
    fn connect(pid: u32) -> io::Result<Network> {
        let path = format!("/proc/{pid}/ns/net");
        let owner = owner_of(&File::open(&path)?)?;
        // It opens this itself, so it only has to be there until it has done so. As
        // long as this process runs, that is.
        let owner_path = format!("/proc/{}/fd/{}", std::process::id(), owner.as_raw_fd());
        let port = match resolves_here() {
            true => "53",
            false => "none",
        };
        let child = Command::new(PASTA)
            .args(["--config-net", "--quiet", "--foreground"])
            .args(["-t", "none", "-u", "none", "-T", port, "-U", port])
            .args(["--userns", &owner_path, "--netns", &path])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut network = Network(child);
        let route = format!("/proc/{pid}/net/route");
        let until = Instant::now() + WITHIN;
        while Instant::now() < until {
            let is_there = fs::read_to_string(&route).is_ok_and(|text| text.lines().count() > 1);
            if is_there {
                return Ok(network);
            }
            if network.0.try_wait()?.is_some() {
                break;
            }
            sleep(LOOK_EVERY);
        }
        Err(io::Error::other("there is no network"))
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn owner_of(network: &File) -> io::Result<OwnedFd> {
    // SAFETY: the file is open during the call, which gives a new one or -1.
    unsafe {
        let owner = libc::ioctl(network.as_raw_fd(), OWNER_OF);
        match owner {
            -1 => Err(io::Error::last_os_error()),
            owner => Ok(OwnedFd::from_raw_fd(owner)),
        }
    }
}

/// Whether the process has another network than this one, and may already be used.
fn has_own_network(pid: u32) -> bool {
    let number = |who: &str| {
        let network = fs::metadata(format!("/proc/{who}/ns/net"));
        network.ok().map(|network| network.ino())
    };
    let its = number(&pid.to_string());
    let is_ready = fs::read_to_string(format!("/proc/{pid}/gid_map"));
    its.is_some() && its != number("self") && is_ready.is_ok_and(|map| !map.trim().is_empty())
}

/// Whether the computer itself answers which address a name has, at the usual port.
fn resolves_here() -> bool {
    fs::read_to_string("/etc/resolv.conf").is_ok_and(|text| names_this_computer(&text))
}

fn names_this_computer(config: &str) -> bool {
    config.lines().any(|line| {
        let mut parts = line.split_whitespace();
        parts.next() == Some("nameserver")
            && parts
                .next()
                .is_some_and(|at| matches!(at, "127.0.0.1" | "::1"))
    })
}

/// Whether Flatpak also works in a network of the launcher.
fn around_works() -> bool {
    let limit = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
    let is_limited = fs::read_to_string(limit).is_ok_and(|text| text.trim() == "1");
    // It could only be reached in the network it is in.
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if is_limited || bus.contains("abstract=") {
        return false;
    }
    // Flatpak makes one more of these inside, so that has to work too.
    let nested = ["--user", "--map-current-user", "--net"];
    let tried = Command::new("unshare")
        .args(nested)
        .arg("unshare")
        .args(nested)
        .arg("true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    tried.is_ok_and(|status| status.success())
}

fn wait<T>(look: impl Fn() -> Option<T>) -> Option<T> {
    let until = Instant::now() + WITHIN;
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if Instant::now() >= until {
            return None;
        }
        sleep(LOOK_EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(command: &Command) -> Vec<&str> {
        let program = command.get_program().to_str();
        let rest = command.get_args().map(|one| one.to_str());
        [program].into_iter().chain(rest).flatten().collect()
    }

    #[test]
    fn the_app_gets_its_arguments_both_ways() {
        let flatpak = || {
            let mut command = Command::new("flatpak");
            command.args(["run", "--user"]);
            command
        };
        let mut around = Way::Around.around(flatpak(), "a.b.C", "c");
        around.arg("link");
        assert_eq!(
            arguments(&around)[4..],
            [
                "--", "sh", "-c", WAIT, "flatpak", "run", "--user", "a.b.C", "link"
            ]
        );
        let mut inside = Way::Inside.around(flatpak(), "a.b.C", "c");
        inside.arg("link");
        let inside = arguments(&inside);
        assert_eq!(
            inside[..4],
            ["flatpak", "run", "--user", "--unshare=network"]
        );
        let end = ["--command=sh", "a.b.C", "-c", WAIT, "c", "link"];
        assert_eq!(inside[inside.len() - end.len()..], end);
    }

    #[test]
    fn what_waits_becomes_the_program_with_all_its_arguments() {
        // Where the tests run, there is a network or the wait is over soon enough.
        if fs::read_to_string("/proc/net/route").is_ok_and(|text| text.lines().count() > 1) {
            let output = Command::new("sh")
                .args(["-c", WAIT, "printf", "%s,", "a b", "c&d"])
                .output()
                .unwrap();
            assert_eq!(output.stdout, b"a b,c&d,");
        }
    }

    #[test]
    fn knows_whether_names_are_looked_up_on_this_computer() {
        assert!(names_this_computer("# x\nnameserver 127.0.0.1\n"));
        assert!(names_this_computer("nameserver ::1"));
        for other in [
            "nameserver 127.0.0.53",
            "nameserver 10.0.0.1",
            "#nameserver ::1",
            "",
        ] {
            assert!(!names_this_computer(other), "{other}");
        }
    }

    #[test]
    fn this_process_has_no_other_network_than_itself() {
        assert!(!has_own_network(std::process::id()));
    }
}
