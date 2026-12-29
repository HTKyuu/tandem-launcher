//! The windows of others on X11, and on Wayland those that XWayland shows. Wayland
//! itself lets no app know about the windows of another one.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::{env, io};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyError;
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::res::{self, ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask, ImageFormat,
    KeyButMask, MapState, UNMAP_NOTIFY_EVENT, UnmapNotifyEvent, WindowClass,
};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;
use x11rb::{atom_manager, errors::ConnectionError};

use crate::platform::Picture;

atom_manager! {
    Atoms: AtomsCookie {
        WM_CHANGE_STATE,
        WM_CLASS,
        WM_DELETE_WINDOW,
        WM_PROTOCOLS,
        WM_STATE,
        _NET_ACTIVE_WINDOW,
    }
}

type Answer<T> = Result<T, Box<dyn Error>>;

/// `WM_STATE` of a window that is minimized.
const ICONIC: u32 = 3;
/// So many windows can be around the one of an app.
const DEEPEST: usize = 3;
/// Smaller ones are only helpers that nobody sees.
const SMALLEST: u16 = 100;
/// To the window manager: a person asked for it, not an app by itself.
const BY_PERSON: u32 = 2;

pub(super) struct X11 {
    connection: RustConnection,
    root: u32,
    atoms: Atoms,
    /// Whether apps can press keys for all others.
    can_press: bool,
    can_look: bool,
}

/// An area of the screen in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Area {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}

/// The window of an app, without the frame around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Window {
    pub number: u32,
    /// Of the process it belongs to.
    pub pid: u32,
    pub area: Area,
    pub is_shown: bool,
    pub is_minimized: bool,
}

/// None if there is no X11, or if it didn't answer. A window that is just gone is the
/// most usual reason for that.
pub(super) fn with<T>(work: impl FnOnce(&X11) -> Answer<T>) -> Option<T> {
    static OPEN: Mutex<Option<Arc<X11>>> = Mutex::new(None);
    let known = || OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    env::var_os("DISPLAY")?;
    let now = known().clone();
    let x11 = match now {
        Some(x11) => x11,
        None => {
            let x11 = Arc::new(X11::open().ok()?);
            known().insert(x11).clone()
        }
    };
    let answer = work(&x11);
    // Errors that nobody has asked for would pile up.
    let is_there = loop {
        match x11.connection.poll_for_event() {
            Ok(Some(_)) => {}
            Ok(None) => break true,
            Err(_) => break false,
        }
    };
    if !is_there {
        *known() = None;
    }
    answer.ok()
}

/// Whether the person is logged in with Wayland, where only some windows are on X11.
pub(super) fn is_on_wayland() -> bool {
    env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
}

impl X11 {
    fn open() -> Answer<X11> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        let has =
            |name| Ok::<_, ConnectionError>(connection.extension_information(name)?.is_some());
        if !has(res::X11_EXTENSION_NAME)? {
            return Err(io::Error::other("it doesn't tell whose a window is").into());
        }
        connection.res_query_version(1, 2)?.reply()?;
        let can_look = has(composite::X11_EXTENSION_NAME)?;
        if can_look {
            connection.composite_query_version(0, 4)?.reply()?;
        }
        let can_press = has(xtest::X11_EXTENSION_NAME)?;
        Ok(X11 {
            connection,
            root,
            atoms,
            can_press,
            can_look,
        })
    }

    pub fn can_press(&self) -> bool {
        self.can_press
    }

    pub fn can_look(&self) -> bool {
        self.can_look
    }

    /// All windows of these processes, the largest one first.
    pub fn windows(&self, pids: &[u32]) -> Answer<Vec<Window>> {
        let owners = self.owners(pids)?;
        if owners.is_empty() {
            return Ok(Vec::new());
        }
        let mask = self.connection.setup().resource_id_mask;
        let mut found = Vec::new();
        let mut level = vec![self.root];
        for _ in 0..DEEPEST {
            let asked: Vec<_> = level
                .iter()
                .map(|&parent| self.connection.query_tree(parent))
                .collect::<Result<_, _>>()?;
            level.clear();
            for answer in asked {
                // It may be gone since.
                let Ok(tree) = answer.reply() else { continue };
                for child in tree.children {
                    match owners.get(&(child & !mask)) {
                        Some(&pid) => found.push((child, pid)),
                        None => level.push(child),
                    }
                }
            }
        }
        let windows = found.into_iter();
        let mut windows: Vec<Window> = windows
            .filter_map(|(number, pid)| self.window(number, pid).ok().flatten())
            .collect();
        windows.sort_by_key(|window| {
            let size = u32::from(window.area.width) * u32::from(window.area.height);
            (!(window.is_shown || window.is_minimized), u32::MAX - size)
        });
        Ok(windows)
    }

    /// The part of the numbers of windows that tells whose they are. It is only for this
    /// that X11 looks a process up itself: what an app says about itself can be wrong,
    /// and in a sandbox it always is.
    fn owners(&self, pids: &[u32]) -> Answer<HashMap<u32, u32>> {
        let wanted: HashSet<u32> = pids.iter().copied().collect();
        let mask = self.connection.setup().resource_id_mask;
        let of_all = ClientIdSpec {
            client: 0,
            mask: ClientIdMask::LOCAL_CLIENT_PID,
        };
        let all = self.connection.res_query_client_ids(&[of_all])?.reply()?;
        let known = all.ids.into_iter().filter_map(|one| {
            let pid = *one.value.first()?;
            Some((one.spec.client & !mask, pid))
        });
        Ok(known.filter(|(_, pid)| wanted.contains(pid)).collect())
    }

    /// None if it isn't one that a person knows as a window.
    fn window(&self, number: u32, pid: u32) -> Answer<Option<Window>> {
        let about = self.connection.get_window_attributes(number)?;
        let area = self.connection.get_geometry(number)?;
        let place = self
            .connection
            .translate_coordinates(number, self.root, 0, 0)?;
        let any = AtomEnum::ANY;
        let class = self
            .connection
            .get_property(false, number, self.atoms.WM_CLASS, any, 0, 1)?;
        let state = self
            .connection
            .get_property(false, number, self.atoms.WM_STATE, any, 0, 1)?;
        let (about, area, place) = (about.reply()?, area.reply()?, place.reply()?);
        let (class, state) = (class.reply()?, state.reply()?);
        let is_window = about.class == WindowClass::INPUT_OUTPUT
            && !about.override_redirect
            && class.value_len > 0
            && area.width >= SMALLEST
            && area.height >= SMALLEST;
        let state = state.value32().and_then(|mut state| state.next());
        Ok(is_window.then_some(Window {
            number,
            pid,
            area: Area {
                x: place.dst_x,
                y: place.dst_y,
                width: area.width,
                height: area.height,
            },
            is_shown: about.map_state == MapState::VIEWABLE && state != Some(ICONIC),
            is_minimized: state == Some(ICONIC),
        }))
    }

    /// Takes them off the screen and out of the taskbar.
    pub fn hide(&self, windows: &[Window]) -> Answer<()> {
        for window in windows {
            self.withdraw(window.number)?;
        }
        self.sync()
    }

    /// The same for the window of the app itself.
    pub fn withdraw_one(&self, window: u32) -> Answer<()> {
        self.withdraw(window)?;
        self.sync()
    }

    pub fn show_one(&self, window: u32) -> Answer<()> {
        self.connection.map_window(window)?;
        self.sync()
    }

    fn withdraw(&self, window: u32) -> Answer<()> {
        self.connection.unmap_window(window)?;
        // One that was minimized is unmapped already, so the window manager has to be
        // told. That is what the rules for them ask for in any case.
        let event = UnmapNotifyEvent {
            response_type: UNMAP_NOTIFY_EVENT,
            sequence: 0,
            event: self.root,
            window,
            from_configure: false,
        };
        let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        self.connection.send_event(false, self.root, to, event)?;
        Ok(())
    }

    pub fn show(&self, windows: &[Window]) -> Answer<()> {
        for window in windows {
            self.connection.map_window(window.number)?;
        }
        self.sync()
    }

    /// Puts it in the taskbar.
    pub fn minimize(&self, window: u32) -> Answer<()> {
        self.tell(window, self.atoms.WM_CHANGE_STATE, [ICONIC, 0, 0, 0, 0])
    }

    /// Brings it to the front, also from the taskbar.
    pub fn activate(&self, window: u32) -> Answer<()> {
        let wish = [BY_PERSON, x11rb::CURRENT_TIME, 0, 0, 0];
        self.tell(window, self.atoms._NET_ACTIVE_WINDOW, wish)
    }

    /// Tells the window manager something about a window.
    fn tell(&self, window: u32, what: u32, words: [u32; 5]) -> Answer<()> {
        let event = ClientMessageEvent::new(32, window, what, words);
        let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        self.connection.send_event(false, self.root, to, event)?;
        self.sync()
    }

    /// Asks the windows of these processes to close, as their button does. False if
    /// there are none.
    pub fn close(&self, pids: &[u32]) -> Answer<bool> {
        let windows = self.windows(pids)?;
        for window in &windows {
            let words = [self.atoms.WM_DELETE_WINDOW, x11rb::CURRENT_TIME, 0, 0, 0];
            let event = ClientMessageEvent::new(32, window.number, self.atoms.WM_PROTOCOLS, words);
            self.connection
                .send_event(false, window.number, EventMask::NO_EVENT, event)?;
        }
        self.sync()?;
        Ok(!windows.is_empty())
    }

    pub fn resize(&self, window: u32, width: u16, height: u16) -> Answer<()> {
        let to = ConfigureWindowAux::new()
            .width(u32::from(width))
            .height(u32::from(height));
        self.connection.configure_window(window, &to)?;
        self.sync()
    }

    /// Where the window is now.
    pub fn area(&self, window: u32) -> Answer<Area> {
        let area = self.connection.get_geometry(window)?;
        let place = self
            .connection
            .translate_coordinates(window, self.root, 0, 0)?;
        let (area, place) = (area.reply()?, place.reply()?);
        Ok(Area {
            x: place.dst_x,
            y: place.dst_y,
            width: area.width,
            height: area.height,
        })
    }

    /// The window the person is in. None if there is none.
    pub fn front(&self) -> Answer<Option<u32>> {
        let atom = self.atoms._NET_ACTIVE_WINDOW;
        let front = self
            .connection
            .get_property(false, self.root, atom, AtomEnum::WINDOW, 0, 1)?
            .reply()?;
        let front = front.value32().and_then(|mut window| window.next());
        Ok(front.filter(|&window| window != 0))
    }

    /// Where the mouse is, and what is held on it and on the keyboard.
    pub fn mouse(&self) -> Answer<((i16, i16), KeyButMask)> {
        let mouse = self.connection.query_pointer(self.root)?.reply()?;
        Ok(((mouse.root_x, mouse.root_y), mouse.mask))
    }

    /// A key that means nothing to anybody now. None if there is none.
    pub fn idle_key(&self) -> Answer<Option<u8>> {
        let setup = self.connection.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let all = self
            .connection
            .get_keyboard_mapping(first, last - first + 1)?
            .reply()?;
        let mut keys = all
            .keysyms
            .chunks(usize::from(all.keysyms_per_keycode).max(1));
        let at = keys.rposition(|meanings| meanings.iter().all(|&meaning| meaning == 0));
        Ok(at.and_then(|at| u8::try_from(at + usize::from(first)).ok()))
    }

    /// Does what `kind` says, as a person at the computer would: one of the four events
    /// for keys and buttons, or a move of the mouse to a spot of the screen.
    pub fn press(&self, kind: u8, detail: u8, (x, y): (i16, i16)) -> Answer<()> {
        let now = x11rb::CURRENT_TIME;
        xtest::fake_input(&self.connection, kind, detail, now, self.root, x, y, 0)?;
        self.sync()
    }

    /// What is in the window, also where others are in front of it.
    pub fn picture(&self, window: u32) -> Answer<Picture> {
        let mode = composite::Redirect::AUTOMATIC;
        self.connection.composite_redirect_window(window, mode)?;
        let picture = self.picture_behind(window);
        self.connection.composite_unredirect_window(window, mode)?;
        picture
    }

    fn picture_behind(&self, window: u32) -> Answer<Picture> {
        let pixmap = self.connection.generate_id()?;
        self.connection
            .composite_name_window_pixmap(window, pixmap)?
            .check()?;
        let taken = self.pixels(pixmap);
        self.connection.free_pixmap(pixmap)?;
        taken
    }

    fn pixels(&self, pixmap: u32) -> Answer<Picture> {
        let size = self.connection.get_geometry(pixmap)?.reply()?;
        let (width, height) = (size.width, size.height);
        let image = self
            .connection
            .get_image(ImageFormat::Z_PIXMAP, pixmap, 0, 0, width, height, u32::MAX)?
            .reply()?;
        let mut bgra = image.data;
        let expected = usize::from(width) * usize::from(height) * 4;
        // Colors of less than 8 bits are from another time.
        if !matches!(image.depth, 24 | 32) || bgra.len() != expected {
            return Err(io::Error::other("it has another format").into());
        }
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Ok(Picture {
            width: width.into(),
            height: height.into(),
            bgra,
        })
    }

    /// Returns when all of it has been done.
    fn sync(&self) -> Answer<()> {
        self.connection
            .get_input_focus()
            .map_err(ReplyError::from)?
            .reply()?;
        Ok(())
    }
}
