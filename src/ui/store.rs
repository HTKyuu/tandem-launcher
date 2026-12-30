//! What the backend has said, and what the person has changed since. A change
//! shows at once and goes back if it can't be saved.

use std::mem::discriminant;

use crate::app::notices::first_letter;
use crate::app::snapshot::{SavedSettings, Snapshot};
use crate::model::automation::Automation;
use crate::model::preset::Preset;
use crate::model::{Account, Closing, FpsCap, MemoryWarning, Settings, StartCooldown};
use crate::model::{Runtime, Style, Theme, Windows};

/// `last_place` and `last_server` are what was last played, so only the backend
/// changes them.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Theme(Theme),
    Style(Style),
    SameServer(bool),
    PlayersOpen(bool),
    Selected(Vec<u64>),
    Windows(Windows),
    Muted(bool),
    StartCooldown(StartCooldown),
    Closing(Closing),
    Transparency(u8),
    PotatoGraphics(bool),
    Rejoin(bool),
    Automations(Vec<Automation>),
    Presets(Vec<Preset>),
    FpsCap(FpsCap),
    RamLimit(Option<u16>),
    SaveRam(bool),
    OneCore(bool),
    MemoryWarning(MemoryWarning),
    StreamerMode(bool),
    DeveloperMode(bool),
    Runtime(Runtime),
}

impl Change {
    pub fn apply(&self, settings: &mut Settings) {
        match self.clone() {
            Change::Theme(theme) => settings.theme = theme,
            Change::Style(style) => settings.style = style,
            Change::SameServer(on) => settings.same_server = on,
            Change::PlayersOpen(on) => settings.players_open = on,
            Change::Selected(selected) => settings.selected = selected,
            Change::Windows(windows) => settings.windows = windows,
            Change::Muted(on) => settings.muted = on,
            Change::StartCooldown(cooldown) => settings.start_cooldown = cooldown,
            Change::Closing(closing) => settings.closing = closing,
            Change::Transparency(percent) => settings.transparency = percent,
            Change::PotatoGraphics(on) => settings.potato_graphics = on,
            Change::Rejoin(on) => settings.rejoin = on,
            Change::Automations(all) => settings.automations = all,
            Change::Presets(all) => settings.presets = all,
            Change::FpsCap(cap) => settings.fps_cap = cap,
            Change::RamLimit(limit) => settings.ram_limit = limit,
            Change::SaveRam(on) => settings.save_ram = on,
            Change::OneCore(on) => settings.one_core = on,
            Change::MemoryWarning(warning) => settings.memory_warning = warning,
            Change::Runtime(runtime) => settings.runtime = runtime,
            Change::StreamerMode(on) => settings.streamer_mode = on,
            Change::DeveloperMode(on) => settings.developer_mode = on,
        }
    }
}

#[derive(Default)]
pub struct Store {
    /// None until the first one has come. Its settings and accounts are never
    /// older than those that came before.
    state: Option<Snapshot>,
    settings_revision: u64,
    /// What the person changed, oldest first, until it is saved. They go on top of
    /// whatever comes, so nothing from there undoes them.
    changes: Vec<Change>,
    /// What only shows while a person tries it out. On top of everything.
    trial: Option<Change>,
    shown: Settings,
    accounts: Vec<Account>,
}

impl Store {
    /// States and answers can overtake each other; the revision tells which
    /// settings and accounts are newer.
    pub fn take(&mut self, mut new: Snapshot) {
        if let Some(old) = self.state.take() {
            if new.revision < old.revision {
                new.accounts = old.accounts;
            }
            if new.revision < self.settings_revision {
                new.settings = old.settings;
            }
            new.revision = new.revision.max(old.revision);
        }
        self.settings_revision = self.settings_revision.max(new.revision);
        self.state = Some(new);
        self.update();
    }

    pub fn state(&self) -> Option<&Snapshot> {
        self.state.as_ref()
    }

    /// With all changes. The default ones until the first state.
    pub fn settings(&self) -> &Settings {
        &self.shown
    }

    /// The accounts as they may be seen. Everything that shows names gets them
    /// from here. The pictures stay.
    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub fn account(&self, user_id: u64) -> Account {
        let known = self.accounts.iter().find(|one| one.user_id == user_id);
        known.cloned().unwrap_or_else(|| Account {
            user_id,
            display_name: "This account".to_owned(),
            ..Account::default()
        })
    }

    /// Shows a change without saving it, in place of the one before, until `change`
    /// is called for the same setting. Saving writes a file, so this is for a
    /// slider that moves.
    pub fn try_out(&mut self, change: Change) {
        self.trial = Some(change);
        self.update();
    }

    /// Shows it at once. True if it has to be saved now; otherwise its turn comes
    /// after the others.
    pub fn change(&mut self, change: Change) -> bool {
        if self.state.is_none() {
            return false;
        }
        let is_same = |trial: &Change| discriminant(trial) == discriminant(&change);
        if self.trial.as_ref().is_some_and(is_same) {
            self.trial = None;
        }
        self.changes.push(change);
        self.update();
        self.changes.len() == 1
    }

    /// What has to be saved next.
    pub fn to_save(&self) -> Option<Settings> {
        let change = self.changes.first()?;
        let mut settings = self.state.as_ref()?.settings.clone();
        change.apply(&mut settings);
        Some(settings)
    }

    /// `to_save` was tried, and this is what is saved now.
    pub fn saved(&mut self, saved: Option<SavedSettings>) {
        if let (Some(saved), Some(state)) = (saved, &mut self.state)
            && saved.revision >= self.settings_revision
        {
            self.settings_revision = saved.revision;
            state.settings = saved.settings;
        }
        if !self.changes.is_empty() {
            self.changes.remove(0);
        }
        self.update();
    }

    fn update(&mut self) {
        let Some(state) = &self.state else { return };
        self.shown = state.settings.clone();
        for change in self.changes.iter().chain(&self.trial) {
            change.apply(&mut self.shown);
        }
        self.accounts = state.accounts.clone();
        if self.shown.streamer_mode {
            for account in &mut self.accounts {
                account.name = first_letter(&account.name);
                account.display_name = first_letter(&account.display_name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::LockState;

    fn state(revision: u64, transparency: u8, names: &[&str]) -> Snapshot {
        let account = |(i, name): (usize, &&str)| Account {
            user_id: i as u64 + 1,
            name: name.to_lowercase(),
            display_name: name.to_string(),
            ..Account::default()
        };
        Snapshot {
            accounts: names.iter().enumerate().map(account).collect(),
            games: Vec::new(),
            settings: Settings {
                transparency,
                ..Settings::default()
            },
            revision,
            autostart: false,
            windows_transparency: true,
            missing: Vec::new(),
            runtime: None,
            lock: LockState::Held,
            running: Vec::new(),
            automations: Vec::new(),
        }
    }

    fn answer(store: &Store, revision: u64) -> Option<SavedSettings> {
        let settings = store.to_save().unwrap();
        Some(SavedSettings { settings, revision })
    }

    #[test]
    fn an_older_state_doesnt_bring_back_old_settings_or_accounts() {
        let mut store = Store::default();
        store.take(state(5, 50, &["Nova", "Mika"]));
        store.take(state(4, 10, &["Nova"]));
        assert_eq!(store.settings().transparency, 50);
        assert_eq!(store.accounts().len(), 2);
        store.take(state(6, 20, &["Nova"]));
        assert_eq!(store.settings().transparency, 20);
        assert_eq!(store.accounts().len(), 1);
    }

    #[test]
    fn a_change_shows_at_once_and_nothing_undoes_it() {
        let mut store = Store::default();
        assert!(!store.change(Change::SameServer(true)));
        store.take(state(1, 0, &[]));
        assert!(store.change(Change::SameServer(true)));
        assert!(!store.change(Change::Rejoin(true)));
        store.take(state(2, 0, &[]));
        assert!(store.settings().same_server && store.settings().rejoin);
        // One at a time, and the second on top of what the first has made.
        assert!(!store.to_save().unwrap().rejoin);
        store.saved(answer(&store, 3));
        assert!(store.to_save().unwrap().same_server && store.to_save().unwrap().rejoin);
        store.saved(answer(&store, 4));
        assert!(store.to_save().is_none());
        assert!(store.settings().same_server && store.settings().rejoin);
    }

    #[test]
    fn a_change_that_cant_be_saved_goes_back() {
        let mut store = Store::default();
        store.take(state(1, 0, &[]));
        store.change(Change::Rejoin(true));
        store.saved(None);
        assert!(!store.settings().rejoin);
    }

    #[test]
    fn a_trial_is_on_top_until_it_is_saved() {
        let mut store = Store::default();
        store.take(state(1, 0, &[]));
        store.try_out(Change::Transparency(30));
        store.change(Change::Rejoin(true));
        assert_eq!(store.to_save().unwrap().transparency, 0);
        store.saved(answer(&store, 2));
        assert_eq!(store.settings().transparency, 30);
        store.change(Change::Transparency(40));
        assert_eq!(store.settings().transparency, 40);
        store.saved(None);
        assert_eq!(store.settings().transparency, 0);
    }

    #[test]
    fn streamer_mode_leaves_only_the_first_letter() {
        let mut store = Store::default();
        store.take(state(1, 0, &["Nova"]));
        store.change(Change::StreamerMode(true));
        assert_eq!(store.accounts()[0].display_name, "N...");
        assert_eq!(store.account(1).name, "n...");
        assert_eq!(store.account(9).display_name, "This account");
    }
}
