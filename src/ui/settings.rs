//! The settings: one page, with a line only between its parts.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Context, Div, Window, div, prelude::*, px};

use super::dock::small_button;
use super::parts::{BOLD, MEDIUM, Pressed, Scale, Slide, Slider, choice, on_off};
use super::store::Change;
use super::{Listener, Root};
use crate::model::{Closing, FpsCap, MemoryWarning, Runtime, Settings, StartCooldown};
use crate::model::{Style, Theme, Windows};
use crate::platform::quiet::{merging_hint, ram_limit_hint};
use crate::platform::shell::glass;
use crate::platform::{ABILITIES, AUTOSTART, Abilities, Behind, IS_EXPERIMENTAL};
use crate::platform::{Installed, NAME, NO_GLASS, Permission, TRAY};

/// The state with the new autostart comes within this time after the answer.
const REPORTED: Duration = Duration::from_millis(500);
/// So often the backend hears of a slider that moves, at most.
const TELL: Duration = Duration::from_millis(100);
/// The step after the last limit.
const NO_LIMIT: i32 = 550;

#[derive(Default)]
pub struct Page {
    /// What the person chose, until the backend reports what became of it.
    wants_autostart: Option<bool>,
    switching: usize,
    last_told: Option<Instant>,
}

fn limit(mb: i32) -> Option<u16> {
    (mb != NO_LIMIT).then_some(mb as u16)
}

impl Root {
    pub fn take_settings(&mut self) {
        // One from before the switch says nothing about it.
        if self.settings.switching == 0 {
            self.settings.wants_autostart = None;
        }
    }

    fn switch_autostart(&mut self, on: bool, cx: &mut Context<Root>) {
        self.settings.wants_autostart = Some(on);
        self.settings.switching += 1;
        let done = self.backend.set_autostart(on);
        cx.spawn(async move |root, cx| {
            // An error means that the app is ending.
            let _ = done.await;
            let is_last = root.update(cx, |root, _| {
                root.settings.switching -= 1;
                root.settings.switching == 0
            });
            if !is_last.unwrap_or(false) {
                return;
            }
            // The state may have been here already, then none comes after it.
            cx.background_executor().timer(REPORTED).await;
            let _ = root.update(cx, |root, cx| {
                root.take_settings();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The window follows every step at once. What is saved writes a file, so the
    /// backend only hears of it now and then.
    fn slide_transparency(&mut self, slide: &Slide, window: &mut Window, cx: &mut Context<Root>) {
        match slide {
            Slide::To(percent) => {
                self.store.try_out(Change::Transparency(*percent as u8));
                let long_ago = |told: Instant| told.elapsed() > TELL;
                let state = self.store.state();
                let saved = state.map_or(0, |state| state.settings.transparency);
                let kind = |percent| Behind::at(percent, true);
                if kind(saved) != kind(*percent as u8)
                    && self.settings.last_told.is_none_or(long_ago)
                {
                    self.settings.last_told = Some(Instant::now());
                    self.change(Change::Transparency(*percent as u8), window, cx);
                    // Still only on trial: if this can't be saved, the knob stays
                    // where it is.
                    self.store.try_out(Change::Transparency(*percent as u8));
                }
            }
            Slide::Done => {
                let percent = self.store.settings().transparency;
                self.change(Change::Transparency(percent), window, cx);
            }
        }
        cx.notify();
    }

    fn slide_ram(&mut self, slide: &Slide, window: &mut Window, cx: &mut Context<Root>) {
        match slide {
            Slide::To(mb) => self.store.try_out(Change::RamLimit(limit(*mb))),
            Slide::Done => {
                let limit = self.store.settings().ram_limit;
                self.change(Change::RamLimit(limit), window, cx);
            }
        }
        cx.notify();
    }

    pub fn draw_settings(&mut self, _: &mut Window, cx: &mut Context<Root>) -> Div {
        let now = self.store.settings().clone();
        let autostart = self.store.state().is_some_and(|state| state.autostart);
        let autostart = self.settings.wants_autostart.unwrap_or(autostart);
        let c = self.look.page;

        // One of a few, by its place.
        let pick = |id,
                    name: &'static str,
                    line,
                    texts: Vec<&'static str>,
                    at,
                    change: fn(usize) -> Change,
                    cx: &mut Context<Root>| {
            let choose = cx.listener(move |root, at: &usize, window, cx| {
                root.change(change(*at), window, cx);
            });
            self.row(name, line)
                .child(choice(id, name, &c, texts, at, choose))
        };
        let theme = pick(
            "theme",
            "Theme",
            None,
            vec!["System default", "Dark", "Light"],
            match now.theme {
                Theme::System => 0,
                Theme::Dark => 1,
                Theme::Light => 2,
            },
            |at| Change::Theme([Theme::System, Theme::Dark, Theme::Light][at]),
            cx,
        );
        let tone = if self.look.light {
            "Silver"
        } else {
            "Graphite"
        };
        let style = pick(
            "style",
            "Style",
            None,
            vec!["Plain", tone],
            match now.style {
                Style::Plain => 0,
                Style::Tone => 1,
            },
            |at| Change::Style([Style::Plain, Style::Tone][at]),
            cx,
        );
        let windows = pick(
            "windows",
            "Roblox windows",
            None,
            vec!["Hide all", "Only first shown", "Show all"],
            match now.windows {
                Windows::HideAll => 0,
                Windows::OnlyMain => 1,
                Windows::ShowAll => 2,
            },
            |at| Change::Windows([Windows::HideAll, Windows::OnlyMain, Windows::ShowAll][at]),
            cx,
        );
        let sound = pick(
            "sound",
            "Roblox sound",
            None,
            vec!["Unmuted", "Muted"],
            now.muted.into(),
            |at| Change::Muted(at == 1),
            cx,
        );
        let cooldown = pick(
            "cooldown",
            "Start cooldown",
            None,
            vec!["1s", "5s", "10s"],
            match now.start_cooldown {
                StartCooldown::One => 0,
                StartCooldown::Five => 1,
                StartCooldown::Ten => 2,
            },
            |at| {
                let all = [StartCooldown::One, StartCooldown::Five, StartCooldown::Ten];
                Change::StartCooldown(all[at])
            },
            cx,
        );
        let closing = pick(
            "closing",
            "When closing",
            None,
            vec![TRAY, "Exit"],
            match now.closing {
                Closing::Tray => 0,
                Closing::Exit => 1,
            },
            |at| Change::Closing([Closing::Tray, Closing::Exit][at]),
            cx,
        );
        let fps = pick(
            "fps",
            "FPS cap",
            None,
            vec!["15", "30", "60"],
            match now.fps_cap {
                FpsCap::Fps15 => 0,
                FpsCap::Fps30 => 1,
                FpsCap::Fps60 => 2,
            },
            |at| Change::FpsCap([FpsCap::Fps15, FpsCap::Fps30, FpsCap::Fps60][at]),
            cx,
        );
        let memory = pick(
            "memory",
            "Memory warning",
            None,
            vec!["1.5 GB", "2 GB", "3 GB"],
            match now.memory_warning {
                MemoryWarning::Mb1536 => 0,
                MemoryWarning::Mb2048 => 1,
                MemoryWarning::Mb3072 => 2,
            },
            |at| {
                use MemoryWarning::{Mb1536, Mb2048, Mb3072};
                Change::MemoryWarning([Mb1536, Mb2048, Mb3072][at])
            },
            cx,
        );

        // Only where Roblox doesn't run by itself.
        let runtime = self.store.state().and_then(|state| state.runtime);
        let runtime = runtime.map(|state| {
            const NAME_OF_IT: &str = "Open Roblox with";
            let (choices, texts) = runtimes(state.installed, now.runtime);
            let at = choices.iter().position(|one| *one == now.runtime);
            let at = at.unwrap_or_default();
            let choose = cx.listener(move |root, at: &usize, window, cx| {
                root.change(Change::Runtime(choices[*at]), window, cx);
            });
            self.row(NAME_OF_IT, state.hint)
                .child(choice("runtime", NAME_OF_IT, &c, texts, at, choose))
        });

        let start = cx.listener(|root, on: &bool, _, cx| root.switch_autostart(*on, cx));
        let start =
            self.row(AUTOSTART, None)
                .child(on_off("autostart", AUTOSTART, &c, autostart, start));
        let switch = |id,
                      name: &'static str,
                      line,
                      is_on,
                      change: fn(bool) -> Change,
                      cx: &mut Context<Root>| {
            let choose = cx.listener(move |root, on: &bool, window, cx| {
                root.change(change(*on), window, cx);
            });
            self.row(name, line)
                .child(on_off(id, name, &c, is_on, choose))
        };
        let same_server = switch(
            "same-server",
            "Same server",
            Some("For accounts started together"),
            now.same_server,
            Change::SameServer,
            cx,
        );
        let streamer = switch(
            "streamer",
            "Streamer mode",
            Some("Hides names"),
            now.streamer_mode,
            Change::StreamerMode,
            cx,
        );
        let developer = switch(
            "developer",
            "Developer mode",
            Some("Shows logs"),
            now.developer_mode,
            Change::DeveloperMode,
            cx,
        );
        let rejoin = switch(
            "rejoin",
            "Auto rejoin",
            None,
            now.rejoin,
            Change::Rejoin,
            cx,
        );
        let potato = switch(
            "potato",
            "Potato graphics",
            Some("Lowest quality"),
            now.potato_graphics,
            Change::PotatoGraphics,
            cx,
        );
        let save_ram = switch(
            "save-ram",
            "Save RAM on macOS",
            Some("Smaller, less sharp windows"),
            now.save_ram,
            Change::SaveRam,
            cx,
        );
        let one_core = switch(
            "one-core",
            "One CPU core per account",
            Some("Hidden only, loads slower"),
            now.one_core,
            Change::OneCore,
            cx,
        );
        let refused = now.potato_graphics.then_some(Permission::Flags);
        let refused = refused.and_then(|flags| self.ask_row(flags, &c, cx));
        let potato = potato.children(refused.map(|row| row.w_full()));
        let transparency = self.transparency_row(&now, cx);
        let ram = self.ram_row(&now, cx);
        // Not what the system can't do anyway.
        let potato = ABILITIES.graphics_flags.then_some(potato);
        let ram = ABILITIES.ram_limit.then_some(ram);
        let save_ram = ABILITIES.save_ram.then_some(save_ram);
        let one_core = ABILITIES.one_core.then_some(one_core);
        let performance = potato.into_iter().chain([fps]);
        let performance = performance
            .chain(ram)
            .chain(save_ram)
            .chain(one_core)
            .chain([memory]);
        let differences: Vec<Div> = differences(ABILITIES, IS_EXPERIMENTAL)
            .into_iter()
            .chain(merging_hint().map(str::to_owned))
            .map(|line| div().py(px(4.)).text_color(c.mute).child(line))
            .collect();

        div()
            .child(part(
                "General",
                true,
                vec![start, closing, streamer, developer],
                &c,
            ))
            .child(part("Look", false, vec![theme, style, transparency], &c))
            .child(part(
                "Roblox",
                false,
                runtime
                    .into_iter()
                    .chain([windows, sound, cooldown, same_server, rejoin])
                    .collect(),
                &c,
            ))
            .child(part("Performance", false, performance.collect(), &c))
            .when(!differences.is_empty(), |page| {
                page.child(part(NAME, false, differences, &c))
            })
    }

    /// The name of a setting and maybe a line below it.
    fn row(&self, name: &'static str, line: Option<&'static str>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .min_h(px(42.))
            .py(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(MEDIUM).child(name))
                    .children(line.map(|line| div().text_color(self.look.page.mute).child(line))),
            )
    }

    fn transparency_row(&self, now: &Settings, cx: &mut Context<Root>) -> Div {
        let c = self.look.page;
        let slide: Listener<Slide> = Rc::new(cx.listener(Root::slide_transparency));
        let slider = Slider {
            id: "transparency",
            label: "Transparency".into(),
            colors: c,
            value: now.transparency.into(),
            text: format!("{} %", now.transparency).into(),
            scale: Scale {
                least: 0,
                most: 100,
                step: 1,
                page: 10,
            },
            slide,
        };
        let is_blurred = Behind::at(now.transparency, true) == Behind::Glass;
        let allowed = self
            .store
            .state()
            .is_none_or(|state| state.windows_transparency);
        self.row("Transparency", None)
            .child(slider)
            .when(is_blurred && !allowed, |row| {
                row.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().text_color(c.mute).child(NO_GLASS))
                        .child(
                            small_button("open-settings", &c, "Open settings")
                                .on_press(|_: &Pressed, _, _| glass::open_transparency_settings()),
                        ),
                )
            })
    }

    fn ram_row(&self, now: &Settings, cx: &mut Context<Root>) -> Div {
        let slide: Listener<Slide> = Rc::new(cx.listener(Root::slide_ram));
        let text = match now.ram_limit {
            Some(mb) => format!("{mb} MB"),
            None => "Off".to_owned(),
        };
        self.row("RAM limit", Some(ram_limit_hint())).child(Slider {
            id: "ram",
            label: "RAM limit".into(),
            colors: self.look.page,
            value: now.ram_limit.map_or(NO_LIMIT, i32::from),
            text: text.into(),
            scale: Scale {
                least: 100,
                most: NO_LIMIT,
                step: 50,
                page: 100,
            },
            slide,
        })
    }
}

/// What a person can choose, with the texts for it: only what is installed, and what
/// they have chosen, or nobody could see what is wrong with it.
fn runtimes(installed: Installed, chosen: Runtime) -> (Vec<Runtime>, Vec<&'static str>) {
    let is_there = |one: Runtime| installed[one as usize];
    let mut choices = Runtime::ALL.to_vec();
    choices.retain(|&one| one == Runtime::Auto || one == chosen || is_there(one));
    let automatic = match Runtime::ALL.into_iter().find(|&one| is_there(one)) {
        Some(Runtime::Sober) => "Automatic (Sober)",
        Some(Runtime::Cordial) => "Automatic (Cordial)",
        Some(Runtime::Nightcap) => "Automatic (Nightcap)",
        Some(Runtime::Mocktail) => "Automatic (Mocktail)",
        Some(Runtime::Auto) | None => Runtime::Auto.name(),
    };
    let text = |one: &Runtime| match one {
        Runtime::Auto => automatic,
        one => one.name(),
    };
    let texts = choices.iter().map(text).collect();
    (choices, texts)
}

/// What is not as on Windows, for the person to read. Nothing on Windows.
fn differences(abilities: Abilities, is_experimental: bool) -> Vec<String> {
    let mut lines = Vec::new();
    if is_experimental {
        lines.push("Several accounts at once are still experimental here.".to_owned());
    }
    let missing: Vec<&str> = [
        (abilities.graphics_flags, "potato graphics"),
        (abilities.ram_limit, "a RAM limit"),
    ]
    .into_iter()
    .filter_map(|(is_there, name)| (!is_there).then_some(name))
    .collect();
    if !missing.is_empty() {
        lines.push(format!("Not possible here: {}.", missing.join(", ")));
    }
    if !abilities.unseen_visits {
        lines.push("A hidden window shows up while an automation uses it.".to_owned());
    }
    lines
}

/// Settings that belong together, below their name.
fn part(name: &'static str, is_first: bool, rows: Vec<Div>, c: &super::theme::Colors) -> Div {
    div()
        .when(!is_first, |part| {
            part.mt(px(14.))
                .pt(px(14.))
                .border_t_1()
                .border_color(c.line)
        })
        .child(
            div()
                .mb(px(4.))
                .text_size(px(16.))
                .font_weight(BOLD)
                .child(name),
        )
        .children(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_say_what_a_system_cant_do() {
        let all = Abilities {
            graphics_flags: true,
            vulkan: true,
            ram_limit: true,
            one_core: true,
            save_ram: false,
            unseen_visits: true,
        };
        assert!(differences(all, false).is_empty());
        let some = Abilities {
            graphics_flags: false,
            ..all
        };
        assert_eq!(
            differences(some, false),
            ["Not possible here: potato graphics."]
        );
        let none = Abilities {
            graphics_flags: false,
            vulkan: false,
            ram_limit: false,
            one_core: false,
            save_ram: false,
            unseen_visits: false,
        };
        assert_eq!(differences(none, true).len(), 3);
    }

    #[test]
    fn only_what_is_installed_can_be_chosen() {
        let texts = |installed, chosen| runtimes(installed, chosen).1;
        let [nothing, both] = [[false; 5], [false, false, true, true, false]];
        assert_eq!(texts(nothing, Runtime::Auto), ["Automatic"]);
        let expected = ["Automatic (Cordial)", "Cordial", "Nightcap"];
        assert_eq!(texts(both, Runtime::Auto), expected);
        assert_eq!(texts(both, Runtime::Nightcap), expected);
        // It was removed after the person had chosen it.
        let expected = ["Automatic (Cordial)", "Sober", "Cordial", "Nightcap"];
        assert_eq!(texts(both, Runtime::Sober), expected);
        assert_eq!(runtimes(both, Runtime::Sober).0[1], Runtime::Sober);
    }
}
