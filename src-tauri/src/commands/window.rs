//! The window with the page: its theme, what is behind the page, and when it is
//! shown.

use std::ffi::c_void;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::window::{Color, Effect, EffectsBuilder};
use tauri::{AppHandle, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::Notify;
use tokio::time::timeout;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

use crate::model::{Settings, Style, Theme};
use crate::requests::Requests;

/// How long the page may take to draw itself. Then the window is shown anyway.
const SHOW_AFTER: Duration = Duration::from_secs(3);
/// What `windows_transparency` was when the window was dressed.
static DRESSED_FOR: AtomicBool = AtomicBool::new(true);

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
    let allowed = windows_transparency();
    DRESSED_FOR.store(allowed, Ordering::SeqCst);
    window.set_theme(forced(settings.theme))?;
    let effect = effect_for(settings.transparency, allowed);
    window.set_effects(effect.map(|effect| EffectsBuilder::new().effect(effect).build()))?;
    let shown = window.theme()?;
    let color = background(shown, settings.style, settings.transparency);
    window.set_background_color(Some(color))
}

/// Whether the person switched "Transparency effects" since the last `dress`.
pub fn is_outdated() -> bool {
    windows_transparency() != DRESSED_FOR.load(Ordering::SeqCst)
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
        return Color(0, 0, 0, 0);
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
                    let clear = Color(0, 0, 0, 0);
                    assert_eq!(background(theme, style, transparency), clear);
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
