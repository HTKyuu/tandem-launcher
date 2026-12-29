//! What `avatars.rs` needs from the launcher.

use std::sync::Arc;
use std::time::Duration;

use tokio::time::{Instant, sleep};

use super::launcher::{Computer, Launcher, known};
use super::notices;
use crate::avatars::{Act, Avatar, AvatarNotice, Group, Item, Look, Piece, Step};
use crate::model::Secret;
use crate::model::preset::ItemId;
use crate::sessions::Starter;
use crate::storage::Store;
use crate::web::{AccountError, WebError};

/// After that the free items are looked up again.
const FRESH: Duration = Duration::from_secs(60 * 60);
/// The same if something was missing.
const FRESH_WITH_GAPS: Duration = Duration::from_secs(60);
/// Roblox takes a moment to draw the new pictures.
const PICTURES_AFTER: [u64; 3] = [3, 10, 30];

/// All free items, and since when they are known.
pub(super) type Known = tokio::sync::Mutex<Option<(Instant, Arc<[Item]>)>>;

fn fresh_for(items: &[Item]) -> Duration {
    let has_gaps = items.is_empty() || items.iter().any(|item| item.picture.is_none());
    if has_gaps { FRESH_WITH_GAPS } else { FRESH }
}

impl<S: Starter + 'static, C: Computer> Launcher<S, C> {
    pub async fn free_items(&self) -> Result<Arc<[Item]>, WebError> {
        let mut known = self.items.lock().await;
        if let Some((since, items)) = &*known
            && since.elapsed() < fresh_for(items)
        {
            return Ok(items.clone());
        }
        match self.web.free_items().await {
            Ok(items) => {
                let items: Arc<[Item]> = items.into();
                *known = Some((Instant::now(), items.clone()));
                Ok(items)
            }
            // The old ones are better than none.
            Err(error) => known.as_ref().map(|known| known.1.clone()).ok_or(error),
        }
    }

    /// Puts the items on those of the accounts that are saved. Answers once it has
    /// begun. False if it hasn't, and the notice says why.
    pub async fn wear(self: &Arc<Self>, users: &[u64], items: &[ItemId], is_all: bool) -> bool {
        if self.is_locked().await {
            return false;
        }
        let look = match self.look(items, is_all).await {
            Ok(look) => look,
            Err(error) => {
                self.tell(notices::of_items(error));
                return false;
            }
        };
        if look.pieces.is_empty() {
            self.tell(notices::NOTHING_FREE);
            return false;
        }
        let saved = self.on_store(Store::saved).await;
        let users = known(&saved, users);
        !self.requests.is_closed() && self.avatars.start(self.clone(), &users, look)
    }

    async fn look(&self, ids: &[ItemId], is_all: bool) -> Result<Look, WebError> {
        let free = self.free_items().await?;
        let mut items: Vec<Item> = Vec::new();
        for id in ids {
            let item = free.iter().find(|item| item.id == *id);
            items.extend(item.cloned());
        }
        // What is picked with a character takes the place of its parts.
        items.sort_by_key(|item| item.group != Group::Characters);
        let pieces = self.web.pieces(&items).await?;
        Ok(Look {
            gone: ids.len() - pieces.len(),
            pieces,
            is_all,
        })
    }
}

impl<S: Starter + 'static, C: Computer> Act for Launcher<S, C> {
    async fn avatar(&self, user_id: u64) -> Result<Avatar, AccountError> {
        let ask = async |s: &Secret| self.web.avatar(s).await;
        self.as_account(user_id, ask).await
    }

    async fn owns(&self, user_id: u64, item: ItemId) -> Result<bool, AccountError> {
        let ask = async |s: &Secret| self.web.owns(s, user_id, item).await;
        self.as_account(user_id, ask).await
    }

    async fn take(&self, user_id: u64, piece: &Piece) -> Result<(), AccountError> {
        let take = async |s: &Secret| self.web.take(s, user_id, piece).await;
        self.as_account(user_id, take).await
    }

    async fn wear(&self, user_id: u64, step: Step<'_>) -> Result<Vec<u64>, AccountError> {
        let wear = async |s: &Secret| self.web.wear(s, step).await;
        self.as_account(user_id, wear).await
    }

    async fn tell(&self, notice: AvatarNotice) {
        let name = match notice {
            AvatarNotice::Limited(user_id, _)
            | AvatarNotice::GaveUp(user_id)
            | AvatarNotice::LoginExpired(user_id)
            | AvatarNotice::HumanCheck(user_id) => self.name_of(user_id).await,
            AvatarNotice::NoConnection | AvatarNotice::Finished { .. } => String::new(),
        };
        Launcher::tell(self, notices::of_avatars(notice, &name));
    }

    fn changed(self: Arc<Self>, users: Vec<u64>) {
        tokio::spawn(async move {
            for seconds in PICTURES_AFTER {
                sleep(Duration::from_secs(seconds)).await;
                self.refresh_avatars(&users).await;
            }
        });
    }
}
