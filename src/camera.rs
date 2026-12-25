//! Pictures of a Roblox window, to pick a spot for a click on. Windows itself makes
//! them, as for a screenshot. While they are taken the window has the size that it
//! gets for clicks, so a spot on the picture is the one that is clicked later.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Error, Interface, Result, factory};

use crate::quiet::Client;
use crate::visit::{Hands, Posed, hands};

/// The first picture comes much faster, unless nothing is drawn there.
const WITHIN: Duration = Duration::from_secs(1);

/// Only what is inside the window, without its frame.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Four bytes for each pixel: blue, green, red and 255.
    pub bgra: Vec<u8>,
}

/// Holds one window in the size for clicks at a time.
#[derive(Default)]
pub struct Camera {
    posed: Mutex<Option<(u64, Posed)>>,
    /// How often it was put away.
    ends: AtomicU64,
}

impl Camera {
    /// What `picture` wants to know. Ask before anything runs later, or a picture
    /// that comes too late would change the window again after `end`.
    pub fn round(&self) -> u64 {
        self.ends.load(Ordering::SeqCst)
    }

    /// Of the first of these accounts whose window is shown. Blocks for a moment.
    pub fn picture(&self, round: u64, clients: &[(u64, Client)]) -> Option<(u64, Picture)> {
        let mut posed = self.posed();
        if self.round() != round {
            return None;
        }
        // While a hidden one is visited, it would look like a shown one.
        let hands = hands();
        for (user_id, client) in clients {
            let (user_id, Some(window)) = (*user_id, client.shown_window()) else {
                continue;
            };
            if posed
                .as_ref()
                .is_none_or(|(id, posed)| *id != user_id || posed.window() != window)
            {
                release(&mut posed, &hands);
                *posed = Posed::new(window, &hands).map(|posed| (user_id, posed));
            }
            let is_ready = posed.as_mut().is_some_and(|(_, posed)| posed.hold(&hands));
            drop(hands);
            return is_ready
                .then(|| picture_of(window))
                .flatten()
                .map(|picture| (user_id, picture));
        }
        release(&mut posed, &hands);
        None
    }

    /// Gives the window the size back that it had. Blocks for a moment.
    pub fn end(&self) {
        self.ends.fetch_add(1, Ordering::SeqCst);
        let mut posed = self.posed();
        release(&mut posed, &hands());
    }

    fn posed(&self) -> MutexGuard<'_, Option<(u64, Posed)>> {
        self.posed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn release(posed: &mut Option<(u64, Posed)>, hands: &Hands) {
    if let Some((_, posed)) = posed.take() {
        posed.release(hands);
    }
}

/// None if Windows can't take one, for example because the window is minimized.
pub fn picture_of(window: HWND) -> Option<Picture> {
    take(window).ok().flatten()
}

fn take(window: HWND) -> Result<Option<Picture>> {
    // SAFETY: a window that is gone gives an error. All pointers are to values that
    // outlive their call, and the pixels are only read while they are mapped.
    unsafe {
        // Fails if the thread has another kind already, which is fine too.
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (Some(device), Some(context)) = (device, context) else {
            return Err(Error::empty());
        };
        let shared: IDirect3DDevice =
            CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
        let item: GraphicsCaptureItem =
            factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                .CreateForWindow(window)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &shared,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            item.Size()?,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        // An older Windows can't leave them out. Then they are in the picture.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture()?;
        let began = Instant::now();
        let frame = loop {
            match pool.TryGetNextFrame() {
                Ok(frame) => break Some(frame),
                Err(_) if began.elapsed() > WITHIN => break None,
                Err(_) => sleep(Duration::from_millis(5)),
            }
        };
        let picture = frame.map(|frame| {
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            let texture: ID3D11Texture2D = access.GetInterface()?;
            // Only a copy can be read.
            let mut kind = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut kind);
            kind.Usage = D3D11_USAGE_STAGING;
            kind.BindFlags = 0;
            kind.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            kind.MiscFlags = 0;
            let mut copy = None;
            device.CreateTexture2D(&kind, None, Some(&mut copy))?;
            let copy = copy.ok_or_else(Error::empty)?;
            context.CopyResource(&copy, &texture);
            let mut pixels = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut pixels))?;
            let row = pixels.RowPitch as usize;
            let all =
                std::slice::from_raw_parts(pixels.pData.cast::<u8>(), row * kind.Height as usize);
            let picture =
                inside(window).and_then(|area| cut(all, row, (kind.Width, kind.Height), area));
            context.Unmap(&copy, 0);
            Ok(picture)
        });
        let _ = (session.Close(), pool.Close());
        picture.transpose().map(Option::flatten)
    }
}

/// Where the inside of the window is on a picture of all of it.
fn inside(window: HWND) -> Option<RECT> {
    let (mut frame, mut inside) = (RECT::default(), RECT::default());
    let mut corner = POINT::default();
    // SAFETY: all of these outlive the calls, and `frame` has the size it says.
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame).cast(),
            size_of::<RECT>() as u32,
        )
        .ok()?;
        GetClientRect(window, &mut inside).ok()?;
        ClientToScreen(window, &mut corner)
            .as_bool()
            .then_some(())?;
    }
    let (left, top) = (corner.x - frame.left, corner.y - frame.top);
    Some(RECT {
        left,
        top,
        right: left + inside.right,
        bottom: top + inside.bottom,
    })
}

/// This area of a picture whose rows are `row` bytes long. None if the picture is
/// smaller, because the window has just changed its size.
fn cut(all: &[u8], row: usize, size: (u32, u32), area: RECT) -> Option<Picture> {
    let [left, top, right, bottom] =
        [area.left, area.top, area.right, area.bottom].map(|side| u32::try_from(side).ok());
    let (left, top, right, bottom) = (left?, top?, right?, bottom?);
    if left >= right || top >= bottom || right > size.0 || bottom > size.1 {
        return None;
    }
    let mut bgra = Vec::with_capacity(((right - left) * (bottom - top) * 4) as usize);
    for y in top..bottom {
        let begin = y as usize * row;
        bgra.extend_from_slice(all.get(begin + left as usize * 4..begin + right as usize * 4)?);
    }
    for pixel in bgra.chunks_exact_mut(4) {
        pixel[3] = u8::MAX;
    }
    Some(Picture {
        width: right - left,
        height: bottom - top,
        bgra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    use crate::quiet::tests::{HIDDEN, Helper, SHOWN, soon};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    fn area(window: HWND) -> RECT {
        let mut area = RECT::default();
        unsafe { GetWindowRect(window, &mut area) }.unwrap();
        area
    }

    #[test]
    fn a_picture_has_only_the_inside_and_the_size_for_clicks() {
        let helper = Helper::start("colored");
        let window = helper.main_window();
        soon(|| helper.main(), SHOWN);
        let before = area(window);
        let camera = Camera::default();
        let clients = [(7, helper.client())];

        // It may take a moment until it is drawn in the new size.
        let last = RefCell::new(None);
        let is_colored = || {
            let picture = camera.picture(camera.round(), &clients);
            let is_colored = picture.as_ref().is_some_and(|(_, one)| {
                // Windows 11 rounds the lower corners.
                let whole = 4 * one.width as usize * (one.height as usize - 10);
                let mut pixels = one.bgra[..whole].chunks_exact(4);
                pixels.all(|pixel| pixel == [30, 20, 200, 255])
            });
            last.replace(picture);
            is_colored
        };
        soon(is_colored, true);
        let (user_id, picture) = last.take().unwrap();
        assert_eq!((user_id, picture.width, picture.height), (7, 800, 630));

        // One that was asked for before the end comes too late.
        let round = camera.round();
        camera.end();
        soon(|| area(window), before);
        assert!(camera.picture(round, &clients).is_none());
        assert_eq!(area(window), before);
    }

    #[test]
    fn a_hidden_window_has_no_picture_and_stays_hidden() {
        let helper = Helper::start("colored");
        soon(|| helper.main(), SHOWN);
        let camera = Camera::default();
        let clients = [(7, helper.client())];
        assert!(camera.posed().is_none());
        helper.client().hide();
        soon(|| helper.main(), HIDDEN);
        assert!(camera.picture(camera.round(), &clients).is_none());
        assert_eq!(helper.main(), HIDDEN);
        assert!(camera.picture(camera.round(), &[]).is_none());
    }

    #[test]
    fn only_the_wanted_part_is_cut_out() {
        // Three wide and two high, with four bytes too many in each row.
        let all: Vec<u8> = (0..32).collect();
        let area = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let picture = cut(&all, 16, (3, 2), area(1, 1, 3, 2)).unwrap();
        assert_eq!((picture.width, picture.height), (2, 1));
        assert_eq!(picture.bgra, [20, 21, 22, 255, 24, 25, 26, 255]);
        assert!(cut(&all, 16, (3, 2), area(1, 1, 4, 2)).is_none());
        assert!(cut(&all, 16, (3, 2), area(-1, 0, 2, 2)).is_none());
        assert!(cut(&all, 16, (3, 2), area(1, 1, 1, 2)).is_none());
    }
}
