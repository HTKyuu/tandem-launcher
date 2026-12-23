//! The window with the page: its theme, what is behind the page, and when it is
//! shown.

use std::ffi::c_void;
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tauri::window::{Color, Effect, EffectsBuilder};
use tauri::{AppHandle, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::Notify;
use tokio::time::timeout;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow,
};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

use crate::model::{Settings, Style, Theme};
use crate::requests::Requests;

/// How long the page may take to draw itself. Then the window is shown anyway.
const SHOW_AFTER: Duration = Duration::from_secs(3);
const CLEAR: Color = Color(0, 0, 0, 0);

/// Creates the window from tauri.conf.json, still hidden.
pub fn create(app: &AppHandle, settings: &Settings) -> tauri::Result<WebviewWindow> {
    let config = &app.config().app.windows[0];
    let window = WebviewWindowBuilder::from_config(app, config)?
        .theme(forced(settings.theme))
        .build()?;
    dress(&window, settings)?;
    Ok(window)
}

/// Gives the window the look that belongs to the settings. In WebView2 the
/// theme of the window is also what the page gets as `prefers-color-scheme`.
pub fn dress(window: &WebviewWindow, settings: &Settings) -> tauri::Result<()> {
    static WORN: Mutex<Look> = Mutex::new(Look::NEW);
    // Does nothing if it is the same.
    window.set_theme(forced(settings.theme))?;
    let look = Look::of(window.theme()?, settings, windows_transparency());
    // Not held while the window changes: that waits for the main thread.
    let worn = *WORN.lock().unwrap_or_else(PoisonError::into_inner);
    for step in steps(worn, look) {
        match step {
            Step::Background(color) => window.set_background_color(Some(color))?,
            Step::Effect(effect) => {
                let config = effect.map(|effect| EffectsBuilder::new().effect(effect).build());
                window.set_effects(config)?;
            }
            Step::Solid => set_clear_on_main_thread(window, false)?,
            Step::Clear => set_clear_on_main_thread(window, true)?,
        }
    }
    *WORN.lock().unwrap_or_else(PoisonError::into_inner) = look;
    Ok(())
}

/// What the window wears, apart from its theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    effect: Option<Effect>,
    background: Color,
}

impl Look {
    /// That of a new window, because tauri.conf.json makes it transparent.
    const NEW: Look = Look {
        effect: None,
        background: CLEAR,
    };

    /// `shown` is the theme and `allowed` whether Windows shows transparency.
    fn of(shown: tauri::Theme, settings: &Settings, allowed: bool) -> Look {
        Look {
            effect: effect_for(settings.transparency, allowed),
            background: background(shown, settings.style, settings.transparency),
        }
    }

    fn is_clear(self) -> bool {
        self.background == CLEAR
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Background(Color),
    Effect(Option<Effect>),
    /// The window lets nothing through, also where the page isn't drawn yet.
    Solid,
    Clear,
}

/// What to change, in an order in which the sharp desktop never shows between
/// glass and a solid window.
fn steps(worn: Look, new: Look) -> Vec<Step> {
    let background =
        (new.background != worn.background).then_some(Step::Background(new.background));
    let effect = (new.effect != worn.effect).then_some(Step::Effect(new.effect));
    let window = match (worn.is_clear(), new.is_clear()) {
        (true, false) => Some(Step::Solid),
        (false, true) => Some(Step::Clear),
        _ => None,
    };
    let steps = if new.is_clear() {
        [effect, window, background]
    } else {
        [background, window, effect]
    };
    steps.into_iter().flatten().collect()
}

fn set_clear_on_main_thread(window: &WebviewWindow, clear: bool) -> tauri::Result<()> {
    let on_main_thread = window.clone();
    window.run_on_main_thread(move || {
        if let Ok(window) = on_main_thread.hwnd() {
            // If it fails, the window looks as before.
            let _ = set_clear(HWND(window.0), clear);
        }
    })
}

/// Whether what is behind the window shows where nothing is drawn. The
/// background alone can't prevent that: it is drawn without opacity.
fn set_clear(window: HWND, clear: bool) -> windows::core::Result<()> {
    // SAFETY: the region is freed only after the call that uses it.
    unsafe {
        // Empty, so nothing is blurred. Tauri does the same for a new window.
        let region = CreateRectRgn(0, 0, -1, -1);
        // Windows refuses to switch it off if there is a region.
        let flags = if clear {
            DWM_BB_ENABLE | DWM_BB_BLURREGION
        } else {
            DWM_BB_ENABLE
        };
        let blur = DWM_BLURBEHIND {
            dwFlags: flags,
            fEnable: clear.into(),
            hRgnBlur: region,
            fTransitionOnMaximized: false.into(),
        };
        let result = DwmEnableBlurBehindWindow(window, &blur);
        let _ = DeleteObject(region.into());
        result
    }
}

/// Whether "Transparency effects" is on in Windows. Without it Windows draws a
/// solid color instead of blurred glass.
pub fn windows_transparency() -> bool {
    let mut value = 0_u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `value` has room for the `size` bytes, and both outlive the call.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast::<c_void>()),
            Some(&mut size),
        )
    };
    is_on(result.is_ok().then_some(value))
}

/// Windows shows transparency as long as the value is missing.
fn is_on(value: Option<u32>) -> bool {
    value != Some(0)
}

/// Opens the page of Windows' settings with "Transparency effects".
pub fn open_transparency_settings() {
    // Explorer is always there, and there is nothing else to try.
    let _ = transparency_settings().spawn();
}

fn transparency_settings() -> Command {
    let mut command = Command::new("explorer.exe");
    command.arg("ms-settings:personalization-colors");
    command
}

/// Shows the window once the page is `ready`, unless the person quit meanwhile.
pub async fn show(window: WebviewWindow, ready: &Notify, requests: &Requests) {
    ready_or_late(ready).await;
    if requests.is_closed() {
        return;
    }
    // Fails only if the window is gone.
    let _ = window.show();
}

async fn ready_or_late(ready: &Notify) {
    let _ = timeout(SHOW_AFTER, ready.notified()).await;
}

/// None follows Windows.
fn forced(theme: Theme) -> Option<tauri::Theme> {
    match theme {
        Theme::System => None,
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Light => Some(tauri::Theme::Light),
    }
}

/// Blurred glass, but not where the page is solid or has no background at all.
fn effect_for(transparency: u8, allowed: bool) -> Option<Effect> {
    (allowed && (1..=99).contains(&transparency)).then_some(Effect::Acrylic)
}

/// At 0 % the same as `--bg` in src/styles.css. Above that nothing, because the
/// page itself draws as much of the color as is left.
fn background(shown: tauri::Theme, style: Style, transparency: u8) -> Color {
    if transparency > 0 {
        return CLEAR;
    }
    let gray = match (shown, style) {
        (tauri::Theme::Light, Style::Plain) => 0xff,
        (tauri::Theme::Light, Style::Tone) => 0xdc,
        (_, Style::Plain) => 0x00,
        (_, Style::Tone) => 0x14,
    };
    Color(gray, gray, gray, 255)
}

#[cfg(test)]
mod tests {
    use tokio::time::Instant;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW,
    };

    use super::*;

    #[test]
    fn only_a_chosen_theme_is_forced() {
        assert_eq!(forced(Theme::System), None);
        assert_eq!(forced(Theme::Dark), Some(tauri::Theme::Dark));
        assert_eq!(forced(Theme::Light), Some(tauri::Theme::Light));
    }

    #[test]
    fn the_background_is_the_one_of_the_page() {
        let css = include_str!("../../../src/styles.css");
        for (theme, style, colors) in [
            (tauri::Theme::Dark, Style::Plain, "black"),
            (tauri::Theme::Dark, Style::Tone, "graphite"),
            (tauri::Theme::Light, Style::Plain, "white"),
            (tauri::Theme::Light, Style::Tone, "silver"),
        ] {
            let (_, rest) = css
                .split_once(&format!("[data-colors=\"{colors}\"]"))
                .unwrap();
            let (_, rest) = rest.split_once("--bg: #").unwrap();
            let (hex, _) = rest.split_once(';').unwrap();
            // All four are shades of gray, so one pair of digits says it all.
            let gray = u8::from_str_radix(&hex.repeat(2)[..2], 16).unwrap();
            assert!(
                hex.bytes()
                    .all(|digit| hex.as_bytes()[..2].contains(&digit))
            );
            let expected = Color(gray, gray, gray, 255);
            assert_eq!(background(theme, style, 0), expected, "{colors}");
        }
    }

    #[test]
    fn the_background_is_clear_only_above_zero() {
        for theme in [tauri::Theme::Dark, tauri::Theme::Light] {
            for style in [Style::Plain, Style::Tone] {
                assert_eq!(background(theme, style, 0).3, 255);
                for transparency in [1, 50, 99, 100] {
                    assert_eq!(background(theme, style, transparency), CLEAR);
                }
            }
        }
    }

    #[test]
    fn only_between_the_ends_and_if_windows_allows_it_is_the_glass_blurred() {
        for (transparency, allowed, effect) in [
            (0, true, None),
            (1, true, Some(Effect::Acrylic)),
            (99, true, Some(Effect::Acrylic)),
            (100, true, None),
            (0, false, None),
            (1, false, None),
            (99, false, None),
            (100, false, None),
        ] {
            let chosen = effect_for(transparency, allowed);
            assert_eq!(chosen, effect, "{transparency} {allowed}");
        }
    }

    fn look(transparency: u8, allowed: bool) -> Look {
        let settings = Settings {
            transparency,
            ..Settings::default()
        };
        Look::of(tauri::Theme::Dark, &settings, allowed)
    }

    #[test]
    fn the_window_itself_is_solid_at_zero() {
        // It has nothing to take off yet, so that isn't tried.
        let solid = look(0, true);
        assert_eq!(
            steps(Look::NEW, solid),
            [Step::Background(solid.background), Step::Solid]
        );
        assert_eq!(
            steps(solid, look(100, true)),
            [Step::Clear, Step::Background(CLEAR)]
        );
    }

    #[test]
    fn nothing_sharp_shows_between_glass_and_solid() {
        let (solid, glass) = (look(0, true), look(50, true));
        assert_eq!(
            steps(glass, solid),
            [
                Step::Background(solid.background),
                Step::Solid,
                Step::Effect(None),
            ]
        );
        assert_eq!(
            steps(solid, glass),
            [
                Step::Effect(Some(Effect::Acrylic)),
                Step::Clear,
                Step::Background(CLEAR),
            ]
        );
    }

    #[test]
    fn windows_accepts_clear_and_solid() {
        // SAFETY: the window is never shown and belongs to this thread.
        unsafe {
            let window = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                None,
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            for clear in [true, false, true, false] {
                assert_eq!(set_clear(window, clear), Ok(()), "{clear}");
            }
            DestroyWindow(window).unwrap();
        }
    }

    #[test]
    fn what_did_not_change_is_left_alone() {
        for transparency in [0, 50, 100] {
            let worn = look(transparency, true);
            assert_eq!(steps(worn, worn), []);
        }
        assert_eq!(steps(look(1, true), look(99, true)), []);
        assert_eq!(steps(look(99, true), look(100, true)), [Step::Effect(None)]);
        assert_eq!(steps(Look::NEW, look(100, true)), []);
    }

    #[test]
    fn switching_transparency_in_windows_changes_only_the_glass() {
        let (off, on) = (look(50, false), look(50, true));
        let glass = Step::Effect(Some(Effect::Acrylic));
        assert_eq!(steps(off, on), [glass]);
        assert_eq!(steps(on, off), [Step::Effect(None)]);
        assert_eq!(steps(look(0, false), look(0, true)), []);
    }

    #[test]
    fn windows_shows_transparency_unless_it_is_switched_off() {
        assert!(!is_on(Some(0)));
        assert!(is_on(Some(1)));
        // Nobody has touched the switch yet.
        assert!(is_on(None));
    }

    #[test]
    fn exactly_the_page_with_the_switch_is_opened() {
        let command = transparency_settings();
        assert_eq!(command.get_program(), "explorer.exe");
        let page = ["ms-settings:personalization-colors"];
        assert!(command.get_args().eq(page));
    }

    #[tokio::test(start_paused = true)]
    async fn the_window_never_stays_hidden() {
        let ready = Notify::new();
        let start = Instant::now();
        ready_or_late(&ready).await;
        assert_eq!(start.elapsed(), SHOW_AFTER);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_is_ready_is_shown_at_once() {
        let ready = Notify::new();
        // Also if it was faster than whoever waits.
        ready.notify_one();
        let start = Instant::now();
        ready_or_late(&ready).await;
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}
