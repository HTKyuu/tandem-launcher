//! Takes pictures of a Roblox window, so that a person can pick a spot on one. Only
//! while somebody looks at them, and only if the person allowed it, see
//! `permissions`. They are never saved.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::autoreleasepool;
use objc2_core_graphics::{CGDataProvider, CGImage};
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
};

use super::plain::{Area, without_title_bar};
use super::windows::{self, Told, title_bar};
use super::{permissions, visit};
use crate::platform::quiet::Client;
use crate::platform::{Permission, Picture};

const TAKES_AT_MOST: Duration = Duration::from_secs(3);

/// Holds one window in the size for clicks at a time.
#[derive(Default)]
pub struct Camera {
    /// How often the window was put away. Not in `posed`: the main thread asks for it,
    /// and that mustn't wait for a window.
    round: AtomicU64,
    posed: Mutex<Posed>,
}

#[derive(Default)]
struct Posed {
    window: Option<Held>,
}

struct Held {
    pid: u32,
    /// Where the window was, and where it is since it got the size.
    was: Area,
    fitted: Area,
}

impl Camera {
    /// What `picture` wants to know. Ask before anything runs later, or a picture
    /// that comes too late would change the window again after `end`.
    pub fn round(&self) -> u64 {
        self.round.load(Ordering::SeqCst)
    }

    /// Of the first of these accounts whose window is shown. Blocks for a moment.
    pub fn picture(&self, round: u64, clients: &[(u64, Client)]) -> Option<(u64, Picture)> {
        if !permissions::has(Permission::Pictures) || !permissions::has(Permission::Input) {
            return None;
        }
        let _hands = visit::hands();
        let mut posed = self.posed();
        if self.round() != round {
            return None;
        }
        autoreleasepool(|_| {
            let shown = clients.iter().find_map(|(user_id, client)| {
                let window = windows::front_of(client.0.pid)?;
                window.is_on_screen.then_some((*user_id, client.0.pid))
            });
            let Some((user_id, pid)) = shown else {
                posed.release();
                return None;
            };
            if posed.window.as_ref().is_some_and(|held| held.pid != pid) {
                posed.release();
            }
            posed.hold(pid)?;
            Some((user_id, picture_of(pid)?))
        })
    }

    /// Gives the window the size back that it had. Blocks for a moment.
    pub fn end(&self) {
        self.round.fetch_add(1, Ordering::SeqCst);
        let _hands = visit::hands();
        let mut posed = self.posed();
        autoreleasepool(|_| posed.release());
    }

    fn posed(&self) -> MutexGuard<'_, Posed> {
        self.posed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Posed {
    /// Gives it the size if it has another one. None if that isn't possible now.
    fn hold(&mut self, pid: u32) -> Option<()> {
        let window = Told::app(pid)?.main_window()?;
        let now = window.area()?;
        if let Some(held) = &self.window
            && (held.fitted.width, held.fitted.height) == (now.width, now.height)
        {
            return Some(());
        }
        // Not while the person may be dragging it. If they gave it another size
        // since, that is its own one from now on.
        if visit::holds_a_button() {
            return None;
        }
        // Before anything is changed, or its own size could get lost halfway.
        let held = self.window.insert(Held {
            pid,
            was: now,
            fitted: visit::fitted(now),
        });
        let worked = visit::fit(&window);
        if let Some(fitted) = window.area() {
            held.fitted = fitted;
        }
        worked.then_some(())
    }

    fn release(&mut self) {
        let Some(held) = self.window.take() else {
            return;
        };
        let Some(window) = Told::app(held.pid).and_then(|app| app.main_window()) else {
            return;
        };
        let Some(now) = window.area() else {
            return;
        };
        if (now.width, now.height) == (held.fitted.width, held.fitted.height) {
            // Where the person moved it, it stays.
            let has_moved = (now.x, now.y) != (held.fitted.x, held.fitted.y);
            let (x, y) = if has_moved {
                (now.x, now.y)
            } else {
                (held.was.x, held.was.y)
            };
            window.put(Area { x, y, ..held.was });
        }
    }
}

/// None if macOS can't take one.
fn picture_of(pid: u32) -> Option<Picture> {
    let window = windows::front_of(pid)?;
    let title_bar = title_bar().round() as usize;
    let size = (
        window.area.width.round() as usize,
        window.area.height.round() as usize,
    );
    let (sender, taken) = mpsc::channel();
    let found = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
        // Dropping the sender is the answer if anything is missing here.
        let sender = sender.clone();
        // SAFETY: macOS gives either the content or an error.
        let Some(content) = (unsafe { content.as_ref() }) else {
            let _ = sender.send(None);
            return;
        };
        // SAFETY: only reads what macOS made, and all outlive the calls.
        unsafe {
            let windows = content.windows();
            let Some(window) = windows.iter().find(|one| one.windowID() == window.number) else {
                let _ = sender.send(None);
                return;
            };
            let filter = SCContentFilter::initWithDesktopIndependentWindow(
                SCContentFilter::alloc(),
                &window,
            );
            let how = SCStreamConfiguration::new();
            how.setWidth(size.0);
            how.setHeight(size.1);
            how.setScalesToFit(true);
            how.setShowsCursor(false);
            how.setIgnoreShadowsSingleWindow(true);
            let done = RcBlock::new(move |image: *mut CGImage, _: *mut NSError| {
                let _ = sender.send(image.as_ref().and_then(|image| read(image, title_bar)));
            });
            SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
                &filter,
                &how,
                Some(&done),
            );
        }
    });
    // SAFETY: the block keeps all it needs, and macOS keeps the block.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, true, &found,
        );
    }
    taken.recv_timeout(TAKES_AT_MOST).ok()?
}

/// Its bytes are blue, green, red and alpha, unless it is told otherwise.
fn read(image: &CGImage, title_bar: usize) -> Option<Picture> {
    let image = Some(image);
    let size = (CGImage::width(image), CGImage::height(image));
    let data = CGDataProvider::data(CGImage::data_provider(image).as_deref())?;
    without_title_bar(
        &data.to_vec(),
        CGImage::bytes_per_row(image),
        size,
        title_bar,
    )
}
