//! Mutes hidden Roblox clients, each on its own. macOS has no volume for another app,
//! but a tap may take what it plays away from the speakers. Nobody reads these taps:
//! the launcher neither hears nor records anything.
//!
//! A tap belongs to the launcher. When that ends, no matter how, macOS removes it and
//! the client can be heard again. So nothing has to be remembered, unlike on Windows.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;
use std::{mem, ptr, thread};

use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::NSObject;
use objc2::{AnyThread, extern_class, extern_methods};
use objc2_foundation::{NSArray, NSNumber};
use tokio::sync::oneshot;

const END_WITHIN: Duration = Duration::from_secs(1);

const SYSTEM: u32 = 1; // kAudioObjectSystemObject
const NOTHING: u32 = 0; // kAudioObjectUnknown
const PROCESS_OF_PID: Address = Address {
    selector: u32::from_be_bytes(*b"id2p"), // kAudioHardwarePropertyTranslatePIDToProcessObject
    scope: u32::from_be_bytes(*b"glob"),    // kAudioObjectPropertyScopeGlobal
    element: 0,                             // kAudioObjectPropertyElementMain
};
/// It isn't sent to the speakers, whether somebody reads the tap or not.
const MUTED: isize = 1; // CATapMuted

/// AudioObjectPropertyAddress.
#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32,
        address: &Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: &mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioHardwareCreateProcessTap(description: &Description, tap: &mut u32) -> i32;
    fn AudioHardwareDestroyProcessTap(tap: u32) -> i32;
}

extern_class!(
    /// Since macOS 14.2.
    #[unsafe(super(NSObject))]
    #[name = "CATapDescription"]
    struct Description;
);

impl Description {
    extern_methods!(
        #[unsafe(method(initStereoMixdownOfProcesses:))]
        #[unsafe(method_family = init)]
        fn of(this: Allocated<Self>, processes: &NSArray<NSNumber>) -> Retained<Self>;

        #[unsafe(method(setMuteBehavior:))]
        #[unsafe(method_family = none)]
        fn set_mute_behavior(&self, behavior: isize);

        #[unsafe(method(setPrivate:))]
        #[unsafe(method_family = none)]
        fn set_private(&self, is_private: bool);
    );
}

/// Does it on a thread of its own, so that the wishes stay in order and nobody waits
/// for the sound system.
pub struct Sound(mpsc::Sender<Wish>);

struct Wish {
    /// Exactly these are to be muted.
    muted: Vec<u32>,
    /// Nothing is muted after this one.
    is_last: bool,
    done: Box<dyn FnOnce() + Send>,
}

impl Sound {
    /// Needs no file to remember anything.
    pub fn of_roblox(_: PathBuf) -> Sound {
        let (wishes, todo) = mpsc::channel::<Wish>();
        thread::spawn(move || {
            let mut taps = HashMap::new();
            for wish in todo {
                autoreleasepool(|_| mute(&mut taps, &wish.muted));
                (wish.done)();
                if wish.is_last {
                    break;
                }
            }
        });
        Sound(wishes)
    }

    /// Mutes these clients, all others can be heard. Has to be called again and again,
    /// because a client begins to play long after it has opened. No sound is ever owed.
    pub async fn mute_only(&self, muted: Vec<u32>) -> bool {
        let (done, is_done) = oneshot::channel();
        self.wish(muted, false, move || {
            let _ = done.send(());
        });
        let _ = is_done.await;
        false
    }

    /// macOS did that when the earlier launcher ended.
    pub fn give_back(&self, _: Vec<u32>) {}

    /// Everyone can be heard, and nobody is muted anymore. Blocks until that is done,
    /// but not for long.
    pub fn end(&self) {
        let (done, is_done) = mpsc::channel();
        self.wish(Vec::new(), true, move || {
            let _ = done.send(());
        });
        let _ = is_done.recv_timeout(END_WITHIN);
    }

    fn wish(&self, muted: Vec<u32>, is_last: bool, done: impl FnOnce() + Send + 'static) {
        // Fails only after the last one.
        let _ = self.0.send(Wish {
            muted,
            is_last,
            done: Box::new(done),
        });
    }
}

fn mute(taps: &mut HashMap<u32, Tap>, pids: &[u32]) {
    let process_of: HashMap<u32, u32> = pids
        .iter()
        .filter_map(|pid| Some((*pid, process(*pid)?)))
        .collect();
    // Also one whose process id now belongs to another process.
    taps.retain(|pid, tap| process_of.get(pid) == Some(&tap.process));
    for (pid, process) in process_of {
        if !taps.contains_key(&pid)
            && let Some(tap) = Tap::on(process)
        {
            taps.insert(pid, tap);
        }
    }
}

/// How the sound system calls this process. None as long as it plays nothing.
fn process(pid: u32) -> Option<u32> {
    let pid = i32::try_from(pid).ok()?;
    let mut process = NOTHING;
    let mut size = mem::size_of::<u32>() as u32;
    // SAFETY: it reads a process id and writes an object id, both of 4 bytes.
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            &PROCESS_OF_PID,
            mem::size_of::<i32>() as u32,
            ptr::from_ref(&pid).cast(),
            &mut size,
            ptr::from_mut(&mut process).cast(),
        )
    };
    (status == 0 && process != NOTHING).then_some(process)
}

/// Its process is silent as long as this is there.
struct Tap {
    process: u32,
    id: u32,
}

impl Tap {
    fn on(process: u32) -> Option<Tap> {
        let mut id = NOTHING;
        // SAFETY: the description is there during the call.
        let status = unsafe { AudioHardwareCreateProcessTap(&description(process), &mut id) };
        (status == 0 && id != NOTHING).then_some(Tap { process, id })
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: the tap was made here and is removed once.
        unsafe { AudioHardwareDestroyProcessTap(self.id) };
    }
}

fn description(process: u32) -> Retained<Description> {
    let processes = NSArray::from_retained_slice(&[NSNumber::new_u32(process)]);
    let description = Description::of(Description::alloc(), &processes);
    description.set_mute_behavior(MUTED);
    // Other apps don't see it.
    description.set_private(true);
    description
}

#[cfg(test)]
mod tests {
    use objc2::msg_send;

    use super::*;

    /// macOS would end the app here if it didn't know one of the names.
    #[test]
    fn macos_knows_what_a_tap_is_to_do() {
        let description = description(7);
        // SAFETY: that is what they return.
        let (behavior, is_private): (isize, bool) = unsafe {
            (
                msg_send![&description, muteBehavior],
                msg_send![&description, isPrivate],
            )
        };
        assert_eq!(behavior, MUTED);
        assert!(is_private);
    }

    #[test]
    fn who_plays_nothing_is_no_process_of_the_sound_system() {
        assert_eq!(process(u32::MAX), None);
        assert_eq!(process(1), None);
    }
}
