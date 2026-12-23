//! The window with the page: its title bar, the color behind the page, and when
//! it is shown.

use std::time::Duration;

use tauri::window::Color;
use tauri::{AppHandle, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::Notify;
use tokio::time::timeout;

use crate::model::{Settings, Style, Theme};
use crate::requests::Requests;

/// How long the page may take to draw itself. Then the window is shown anyway.
const SHOW_AFTER: Duration = Duration::from_secs(3);

/// Creates the window from tauri.conf.json, still hidden.
pub fn create(app: &AppHandle, settings: &Settings) -> tauri::Result<WebviewWindow> {
    let config = &app.config().app.windows[0];
    let window = WebviewWindowBuilder::from_config(app, config)?
        .theme(forced(settings.theme))
        .build()?;
    dress(&window, settings)?;
    Ok(window)
}

/// Gives the window the colors that belong to the settings. In WebView2 the
/// theme of the window is also what the page gets as `prefers-color-scheme`.
pub fn dress(window: &WebviewWindow, settings: &Settings) -> tauri::Result<()> {
    window.set_theme(forced(settings.theme))?;
    window.set_background_color(Some(background(window.theme()?, settings.style)))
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

/// The same as `--bg` in src/styles.css.
fn background(shown: tauri::Theme, style: Style) -> Color {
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
            assert_eq!(background(theme, style), expected, "{colors}");
        }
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
