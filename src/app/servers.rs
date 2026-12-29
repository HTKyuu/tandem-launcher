//! The private servers of the saved games.

use super::launcher::{Computer, Launcher};
use super::notices;
use crate::link::{ServerLink, parse_server};
use crate::model::{Game, Saved, Secret, Server};
use crate::sessions::Starter;
use crate::storage::Store;
use crate::web::AccountError;

/// No name is longer.
const LONGEST_NAME: usize = 60;

impl<S: Starter + 'static, C: Computer> Launcher<S, C> {
    /// Saves the private server of this link for the game, or gives it the new name
    /// if it is saved already. False if that didn't work. The notice says why.
    pub async fn add_server(&self, place_id: u64, name: &str, link: &str) -> bool {
        let (its_place, link_code) = match self.find_server(place_id, link).await {
            Ok(found) => found,
            Err(notice) => {
                self.tell(notice);
                return false;
            }
        };
        let name: String = name.trim().chars().take(LONGEST_NAME).collect();
        self.save(move |store| {
            store.update(|saved| {
                if let Some(game) = game_in(saved, place_id) {
                    keep_server(game, name, its_place, link_code.expose());
                }
            })
        })
        .await
    }

    pub async fn remove_server(&self, place_id: u64, server_id: u64) {
        let remove = move |saved: &mut Saved| {
            if let Some(game) = game_in(saved, place_id) {
                game.servers.retain(|server| server.id != server_id);
            }
            // A later one could get its id.
            let settings = &mut saved.settings;
            if settings.last_place == Some(place_id) && settings.last_server == Some(server_id) {
                settings.last_server = None;
            }
        };
        self.save(move |store| store.update(remove)).await;
    }

    /// The place and the code of the link, or why it can't be added to this game.
    async fn find_server(&self, place_id: u64, link: &str) -> Result<(u64, Secret), &'static str> {
        let (its_place, link_code) = match parse_server(link).ok_or(notices::NOT_A_SERVER)? {
            ServerLink::Known {
                place_id,
                link_code,
            } => (place_id, link_code),
            ServerLink::Shared(code) => self.look_up(&code).await?,
        };
        if its_place == place_id {
            return Ok((its_place, link_code));
        }
        // It can still be another place of the same game.
        let mut saved = self.on_store(Store::saved).await;
        let universe_id = game_in(&mut saved, place_id).map(|game| game.universe_id);
        let its_game = self.web.game(its_place).await.map_err(notices::of_game)?;
        match universe_id == Some(its_game.universe_id) {
            true => Ok((its_place, link_code)),
            false => Err(notices::OTHER_GAME),
        }
    }

    /// Roblox only tells an account where a shared link leads.
    async fn look_up(&self, code: &Secret) -> Result<(u64, Secret), &'static str> {
        let saved = self.on_store(Store::saved).await;
        let mut notice = notices::NEEDS_ACCOUNT;
        for account in saved.accounts.iter().filter(|one| !one.needs_login) {
            let ask = async |s: &Secret| self.web.shared_server(s, code).await;
            match self.as_account(account.user_id, ask).await {
                Ok(found) => return found.ok_or(notices::DEAD_LINK),
                // Another one may still be logged in.
                Err(AccountError::LoginExpired) => {}
                Err(error @ (AccountError::HumanCheck | AccountError::Limited(_))) => {
                    notice = notices::of_shared_link(error);
                }
                Err(error) => return Err(notices::of_shared_link(error)),
            }
        }
        Err(notice)
    }
}

fn game_in(saved: &mut Saved, place_id: u64) -> Option<&mut Game> {
    let mut games = saved.games.iter_mut();
    games.find(|game| game.place_id == place_id)
}

/// Without a name it gets a number, or keeps the one it had.
fn keep_server(game: &mut Game, name: String, place_id: u64, link_code: &str) {
    let mut servers = game.servers.iter_mut();
    if let Some(same) = servers.find(|server| server.link_code == link_code) {
        if !name.is_empty() {
            same.name = name;
        }
        return;
    }
    let id = game.servers.iter().map(|server| server.id).max();
    let id = id.unwrap_or(0) + 1;
    game.servers.push(Server {
        id,
        name: match name.is_empty() {
            true => format!("Server {id}"),
            false => name,
        },
        place_id,
        link_code: link_code.to_owned(),
    });
}
