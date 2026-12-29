//! What `friends.rs` needs from the launcher.

use std::collections::HashMap;
use std::sync::Arc;

use super::launcher::{Computer, Launcher, known};
use super::notices;
use crate::friends::{Act, FriendNotice};
use crate::model::{Account, Secret};
use crate::sessions::Starter;
use crate::storage::Store;
use crate::web::{AccountError, Friendship, Reply};

impl<S: Starter + 'static, C: Computer> Launcher<S, C> {
    /// Makes those of the accounts friends with each other that are saved. Returns
    /// at once. False if there are fewer than two or it is busy.
    pub async fn make_friends(self: &Arc<Self>, users: &[u64]) -> bool {
        if self.is_locked().await {
            return false;
        }
        let saved = self.on_store(Store::saved).await;
        !self.requests.is_closed() && self.friends.start(self.clone(), &known(&saved, users))
    }

    /// Calls Roblox as this account. Never drop this halfway: Roblox may just be
    /// replacing the session.
    pub(super) async fn as_account<T>(
        &self,
        user_id: u64,
        call: impl AsyncFnOnce(&Secret) -> Reply<T, AccountError>,
    ) -> Result<T, AccountError> {
        let _under_way = self.requests.begin().ok_or(AccountError::Quitting)?;
        let expire = |account: &mut Account| account.needs_login = true;
        let Some(mut session) = self.on_store(move |store| store.session(user_id)).await else {
            self.update_login(user_id, None, expire).await;
            return Err(AccountError::LoginExpired);
        };
        let reply = call(&session).await;
        let is_same = self.renew(user_id, &mut session, reply.new_session).await;
        if is_same && matches!(reply.value, Err(AccountError::LoginExpired)) {
            self.update_login(user_id, Some(session), expire).await;
        }
        reply.value
    }
}

impl<S: Starter + 'static, C: Computer> Act for Launcher<S, C> {
    async fn friendships(
        &self,
        user_id: u64,
        others: Vec<u64>,
    ) -> Result<HashMap<u64, Friendship>, AccountError> {
        let ask = async |s: &Secret| self.web.friendships(s, user_id, &others).await;
        self.as_account(user_id, ask).await
    }

    async fn request(&self, user_id: u64, to: u64) -> Result<(), AccountError> {
        let ask = async |s: &Secret| self.web.request_friendship(s, to).await;
        self.as_account(user_id, ask).await
    }

    async fn accept(&self, user_id: u64, from: u64) -> Result<(), AccountError> {
        let accept = async |s: &Secret| self.web.accept_friendship(s, from).await;
        self.as_account(user_id, accept).await
    }

    async fn tell(&self, notice: FriendNotice) {
        let name = match notice {
            FriendNotice::Limited(user_id, _)
            | FriendNotice::GaveUp(user_id)
            | FriendNotice::LoginExpired(user_id)
            | FriendNotice::HumanCheck(user_id) => self.name_of(user_id).await,
            FriendNotice::NoConnection
            | FriendNotice::Finished(_)
            | FriendNotice::Incomplete(..) => String::new(),
        };
        Launcher::tell(self, notices::of_friends(notice, &name));
    }
}
