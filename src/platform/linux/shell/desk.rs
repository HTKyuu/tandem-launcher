//! The icon in the tray, and what makes sure that the app runs only once.
//!
//! GNOME shows such icons only with an extension. So the app never counts on it: a
//! second start always opens the window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::{Error, Icon as Picture, MenuItem};

use super::ending;
use crate::IDENTIFIER;
use crate::platform::folders;
use crate::platform::linux::private_folder;
use crate::platform::unix::door;

/// For desktops that don't know the icon by its name, as with an AppImage.
pub(super) const ICON: &[u8] = include_bytes!("../../../../assets/linux/tray.argb");
pub(super) const ICON_SIZE: i32 = 48;

/// Whether the icon can be seen now.
static IS_SHOWN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Show the window: a click in the tray or a second start.
    Open,
    Quit,
    /// The app has to end in order at once. It is gone as soon as this was heard.
    End,
}

type Calls = Arc<Mutex<dyn Fn(Call) + Send>>;

pub struct Only(door::Only);

/// None if the app runs already. Then that one opens its window.
pub fn only_once(identifier: &str) -> Option<Only> {
    let folder = folders::data().join(identifier);
    // The links of private servers are in there, and a home can be open to others.
    let _ = private_folder(&folder);
    door::only_once_in(&folder).map(Only)
}

/// The icon goes with it.
pub struct Tray(#[allow(dead_code)] Handle<Icon>);

impl Only {
    /// From now on `calls` hears of everything, also on other threads.
    pub fn listen(&self, with_tray: bool, calls: impl Fn(Call) + Send + 'static) -> Option<Tray> {
        let calls: Calls = Arc::new(Mutex::new(calls));
        let opened = calls.clone();
        self.0.answer(move || tell(&opened, Call::Open));
        let ended = calls.clone();
        ending::on_signal(move || tell(&ended, Call::End));
        if !with_tray {
            return None;
        }
        // Before it starts, because it tells right then if there is no place for it.
        IS_SHOWN.store(true, Ordering::SeqCst);
        // One that is started later, as an extension of GNOME can be, still gets it.
        let tray = Icon { calls }.assume_sni_available(true).spawn();
        if tray.is_err() {
            IS_SHOWN.store(false, Ordering::SeqCst);
        }
        tray.ok().map(Tray)
    }
}

/// Whether a person could bring a hidden window back with the icon.
pub(super) fn has_tray() -> bool {
    IS_SHOWN.load(Ordering::SeqCst)
}

fn tell(calls: &Calls, call: Call) {
    calls.lock().unwrap_or_else(PoisonError::into_inner)(call);
}

struct Icon {
    calls: Calls,
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        IDENTIFIER.into()
    }

    fn title(&self) -> String {
        "Tandem Launcher".into()
    }

    fn icon_name(&self) -> String {
        IDENTIFIER.into()
    }

    fn icon_pixmap(&self) -> Vec<Picture> {
        vec![Picture {
            width: ICON_SIZE,
            height: ICON_SIZE,
            data: ICON.to_vec(),
        }]
    }

    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        tell(&self.calls, Call::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let item = |label: &str, call| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |icon: &mut Icon, _| tell(&icon.calls, call)),
                ..Default::default()
            }
            .into()
        };
        vec![item("Open", Call::Open), item("Quit", Call::Quit)]
    }

    fn tray_available(&self) {
        IS_SHOWN.store(true, Ordering::SeqCst);
    }

    /// Goes on waiting for one.
    fn tray_unavailable(&self, _: Error) -> bool {
        IS_SHOWN.store(false, Ordering::SeqCst);
        true
    }
}
