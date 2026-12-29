//! The requests to Roblox.
//!
//! The session cookie and the launch ticket work like passwords. The cookie only
//! goes over https to `*.roblox.com`, redirects are off, and no error carries
//! anything that was sent or received.

mod wardrobe;

use std::collections::HashMap;
use std::time::Duration;

use cookie::Cookie;
use cookie::time::OffsetDateTime;
use reqwest::header::{
    CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HeaderMap, HeaderValue, REFERER, RETRY_AFTER, SET_COOKIE,
};
use reqwest::{Client, RequestBuilder, Response, StatusCode, Url, redirect};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::link::is_code;
use crate::model::{Account, Game, Secret};
use crate::requests::Requests;

const TIMEOUT: Duration = Duration::from_secs(15);
/// The waits before the three repeats of a request Roblox had too many of.
const WAITS: [u64; 3] = [2, 5, 10];
const LONGEST_WAIT: u64 = 30;
/// In bytes. Those of 150 × 150 pixels have about 30 KB.
const LARGEST_PICTURE: usize = 2 * 1024 * 1024;
pub(crate) const SESSION_COOKIE: &str = ".ROBLOSECURITY";
const CSRF_HEADER: &str = "x-csrf-token";
/// Comes when Roblox wants a captcha or the like first.
const CHALLENGE_HEADER: &str = "rblx-challenge-id";
const TICKET_HEADER: &str = "rbx-authentication-ticket";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebError {
    LoginExpired,
    /// And how long Roblox wants to have a break.
    TooManyRequests(Option<Duration>),
    NoConnection,
    NotFound,
    /// An answer that doesn't fit, with its status.
    Unexpected(u16),
}

/// How an account stands to another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Friendship {
    NotFriends,
    Friends,
    RequestSent,
    RequestReceived,
}

/// Why something an account wanted to do didn't work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    /// Too many requests, and how long Roblox wants the account to wait.
    Limited(Option<Duration>),
    LoginExpired,
    /// Roblox wants to see that a person does it.
    HumanCheck,
    NoConnection,
    /// Roblox doesn't do it, whatever the reason.
    Refused,
    /// The app is quitting.
    Quitting,
}

impl From<WebError> for AccountError {
    fn from(error: WebError) -> AccountError {
        match error {
            WebError::LoginExpired => AccountError::LoginExpired,
            WebError::TooManyRequests(asked) => AccountError::Limited(asked),
            WebError::NoConnection => AccountError::NoConnection,
            WebError::NotFound | WebError::Unexpected(_) => AccountError::Refused,
        }
    }
}

/// The answer to a request made with a session cookie.
#[derive(Debug)]
pub struct Reply<T, E = WebError> {
    pub value: Result<T, E>,
    /// Set if Roblox replaced the cookie, also when the call failed. Save it:
    /// the old one may stop working.
    pub new_session: Option<Secret>,
}

pub struct Web {
    client: Client,
    /// The test server that stands in for every host.
    base: Option<String>,
    /// Tells when the app is quitting.
    requests: Requests,
    /// Tests set this to note the waits instead of sitting them out. Tokio's
    /// paused time can't do that: it also runs out the request timeout while an
    /// answer is on its way.
    #[cfg(test)]
    waited: Option<std::sync::Mutex<Vec<Duration>>>,
}

impl Web {
    pub fn new(requests: Requests) -> Web {
        Web::build(None, TIMEOUT).with_requests(requests)
    }

    /// Sends the requests for every host to `url`, cookies included.
    #[cfg(test)]
    pub fn with_base(url: &str) -> Web {
        Web::build(Some(url), TIMEOUT)
    }

    /// Quitting ends the waits of these.
    pub(crate) fn with_requests(self, requests: Requests) -> Web {
        Web { requests, ..self }
    }

    fn build(base: Option<&str>, timeout: Duration) -> Web {
        let client = Client::builder()
            .user_agent("TandemLauncher")
            .timeout(timeout)
            .redirect(redirect::Policy::none())
            .referer(false);
        let client = match base {
            None => client.https_only(true),
            Some(_) => client.no_proxy(),
        };
        Web {
            client: client.build().expect("Windows provides TLS"),
            base: base.map(|url| url.trim_end_matches('/').to_string()),
            requests: Requests::default(),
            #[cfg(test)]
            waited: None,
        }
    }

    /// The picture of an account or a game. None if there is none to be had.
    /// Nothing of the account goes with the request.
    pub async fn picture(&self, url: &str) -> Option<Vec<u8>> {
        if !is_roblox_picture(url) {
            return None;
        }
        let mut answer = self.client.get(url).send().await.ok()?;
        if answer.status() != StatusCode::OK {
            return None;
        }
        let mut picture = Vec::new();
        while let Some(part) = answer.chunk().await.ok()? {
            picture.extend_from_slice(&part);
            if picture.len() > LARGEST_PICTURE {
                return None;
            }
        }
        Some(picture)
    }

    pub async fn who_am_i(&self, s: &Secret) -> Reply<Account> {
        let mut session = Session::new(s);
        let account = self.account(&mut session).await;
        session.reply(account)
    }

    async fn account(&self, session: &mut Session) -> Result<Account, WebError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct User {
            id: u64,
            name: String,
            display_name: String,
        }

        let url = self.url("users", "/v1/users/authenticated");
        let user: User = self.get(&url, Some(session)).await?;
        Ok(Account {
            user_id: user.id,
            name: user.name,
            display_name: user.display_name,
            avatar_url: None,
            needs_login: false,
        })
    }

    /// A one-time ticket that starts Roblox logged in as this account. Doesn't
    /// repeat it if there were too many requests: all accounts have to wait then.
    pub async fn ticket(&self, s: &Secret) -> Reply<Secret> {
        let mut session = Session::new(s);
        let ticket = self.ask_for_ticket(&mut session).await;
        session.reply(ticket)
    }

    async fn ask_for_ticket(&self, session: &mut Session) -> Result<Secret, WebError> {
        let url = self.url("auth", "/v1/authentication-ticket/");
        let mut retries = WAITS.len();
        let mut csrf: Option<HeaderValue> = None;
        let mut negotiate = false;
        loop {
            let mut request = self
                .client
                .post(&url)
                .header(REFERER, "https://www.roblox.com/")
                .header(CONTENT_TYPE, "application/json")
                // Left out for an empty body, and a POST may be refused without it.
                .header(CONTENT_LENGTH, 0);
            if let Some(token) = &csrf {
                request = request.header(CSRF_HEADER, token.clone());
            }
            if negotiate {
                request = request.header("RBXAuthenticationNegotiation", "1");
            }
            let response = self
                .send(request, Some(&mut *session), &mut retries)
                .await?;
            let status = response.status();

            // The first refusal hands out the csrf token. If the token isn't
            // enough either, one last try asks for negotiation.
            if status == StatusCode::FORBIDDEN && !negotiate {
                let newer = response.headers().get(CSRF_HEADER).cloned();
                if csrf.is_some() {
                    negotiate = true;
                } else if newer.is_none() {
                    return Err(unexpected(status));
                }
                if self.requests.is_closed() {
                    // Nobody needs the ticket anymore, but the cookie may be new.
                    return Err(unexpected(status));
                }
                csrf = newer.or(csrf);
                continue;
            }

            let ticket = response
                .headers()
                .get(TICKET_HEADER)
                .and_then(|value| value.to_str().ok())
                .filter(|value| status.is_success() && !value.is_empty())
                .ok_or(unexpected(status))?;
            return Ok(Secret::new(ticket));
        }
    }

    /// How each of the `others` stands to the account.
    pub async fn friendships(
        &self,
        s: &Secret,
        user_id: u64,
        others: &[u64],
    ) -> Reply<HashMap<u64, Friendship>, AccountError> {
        let mut session = Session::new(s);
        let mut found = HashMap::new();
        // An address can't be of any length.
        for group in others.chunks(100) {
            let ids: Vec<String> = group.iter().map(u64::to_string).collect();
            let path = format!(
                "/v1/users/{user_id}/friends/statuses?userIds={}",
                ids.join(",")
            );
            let request = self.client.get(self.url("friends", &path));
            match self.ask_for_friendships(request, &mut session).await {
                Ok(more) => found.extend(more),
                Err(error) => return session.reply(Err(error)),
            }
        }
        session.reply(Ok(found))
    }

    async fn ask_for_friendships(
        &self,
        request: RequestBuilder,
        session: &mut Session,
    ) -> Result<HashMap<u64, Friendship>, AccountError> {
        #[derive(Deserialize)]
        struct Statuses {
            data: Vec<Status>,
        }
        #[derive(Deserialize)]
        struct Status {
            id: u64,
            /// Roblox documents numbers, but it also has names for them.
            status: serde_json::Value,
        }

        let body = self.account_answer(request, session).await?;
        let statuses: Statuses =
            serde_json::from_slice(&body).map_err(|_| AccountError::Refused)?;
        let of = |status: &serde_json::Value| match (status.as_u64(), status.as_str()) {
            (Some(1), _) | (_, Some("Friends")) => Friendship::Friends,
            (Some(2), _) | (_, Some("RequestSent")) => Friendship::RequestSent,
            (Some(3), _) | (_, Some("RequestReceived")) => Friendship::RequestReceived,
            _ => Friendship::NotFriends,
        };
        let found = statuses.data.iter().map(|one| (one.id, of(&one.status)));
        Ok(found.collect())
    }

    /// Sends a friend request to the other account.
    pub async fn request_friendship(&self, s: &Secret, to: u64) -> Reply<(), AccountError> {
        let path = format!("/v1/users/{to}/request-friendship");
        self.change_friendship(s, &path, r#"{"friendshipOriginSourceType":"UserProfile"}"#)
            .await
    }

    /// Accepts the friend request of the other account.
    pub async fn accept_friendship(&self, s: &Secret, from: u64) -> Reply<(), AccountError> {
        let path = format!("/v1/users/{from}/accept-friend-request");
        self.change_friendship(s, &path, "{}").await
    }

    async fn change_friendship(
        &self,
        s: &Secret,
        path: &str,
        body: &'static str,
    ) -> Reply<(), AccountError> {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Done {
            success: Option<bool>,
            is_captcha_required: Option<bool>,
        }

        let request = self
            .client
            .post(self.url("friends", path))
            .header(REFERER, "https://www.roblox.com/")
            .header(CONTENT_TYPE, "application/json")
            .body(body);
        let mut session = Session::new(s);
        let answer = self.account_answer(request, &mut session).await;
        session.reply(answer.and_then(|body| {
            let done: Done = serde_json::from_slice(&body).unwrap_or_default();
            if done.is_captcha_required == Some(true) {
                Err(AccountError::HumanCheck)
            } else if done.success == Some(false) {
                Err(AccountError::Refused)
            } else {
                Ok(())
            }
        }))
    }

    /// The body of a good answer. Unlike `send` it doesn't wait if there were too
    /// many requests: the person is to be told.
    async fn account_answer(
        &self,
        request: RequestBuilder,
        session: &mut Session,
    ) -> Result<Vec<u8>, AccountError> {
        #[derive(Deserialize)]
        struct Errors {
            errors: Vec<Code>,
        }
        #[derive(Deserialize)]
        struct Code {
            code: i64,
        }
        /// "The user has not passed the captcha."
        const NO_CAPTCHA: i64 = 14;

        let mut csrf: Option<HeaderValue> = None;
        loop {
            let mut attempt = request.try_clone().expect("the body is not a stream");
            if let Some(token) = &csrf {
                attempt = attempt.header(CSRF_HEADER, token.clone());
            }
            let response = self.send_once(attempt, Some(&mut *session)).await?;
            let status = response.status();
            let headers = response.headers();
            // The first refusal hands out the csrf token.
            if status == StatusCode::FORBIDDEN && csrf.is_none() {
                csrf = headers.get(CSRF_HEADER).cloned();
                if csrf.is_some() {
                    continue;
                }
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                return Err(AccountError::Limited(retry_after(headers)));
            }
            if headers.contains_key(CHALLENGE_HEADER) {
                return Err(AccountError::HumanCheck);
            }
            let body = response.bytes().await;
            let body = body.map_err(|_| AccountError::NoConnection)?;
            if status.is_success() {
                return Ok(body.into());
            }
            let codes = serde_json::from_slice::<Errors>(&body).map(|body| body.errors);
            let is_captcha = codes.is_ok_and(|codes| codes.iter().any(|e| e.code == NO_CAPTCHA));
            return Err(if is_captcha {
                AccountError::HumanCheck
            } else {
                AccountError::Refused
            });
        }
    }

    /// The place and the link code that a shared link to a private server leads
    /// to. None if it leads nowhere any more.
    pub async fn shared_server(
        &self,
        s: &Secret,
        code: &Secret,
    ) -> Reply<Option<(u64, Secret)>, AccountError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Answer {
            private_server_invite_data: Option<Invite>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Invite {
            place_id: Option<u64>,
            link_code: Option<String>,
        }

        let body = json!({"linkId": code.expose(), "linkType": "Server"});
        let request = self
            .client
            .post(self.url("apis", "/sharelinks/v1/resolve-link"))
            .header(REFERER, "https://www.roblox.com/")
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string());
        let mut session = Session::new(s);
        let answer = self.account_answer(request, &mut session).await;
        session.reply(answer.and_then(|body| {
            let answer: Answer =
                serde_json::from_slice(&body).map_err(|_| AccountError::Refused)?;
            Ok(answer.private_server_invite_data.and_then(|invite| {
                let link_code = invite.link_code.filter(|code| is_code(code))?;
                let place_id = invite.place_id.filter(|id| *id > 0)?;
                Some((place_id, Secret::new(link_code)))
            }))
        }))
    }

    pub async fn game(&self, place_id: u64) -> Result<Game, WebError> {
        #[derive(Deserialize)]
        struct Universe {
            // Null for a place that doesn't exist, but it has to be there.
            #[serde(rename = "universeId", deserialize_with = "Option::deserialize")]
            id: Option<u64>,
        }
        #[derive(Deserialize)]
        struct Games {
            data: Vec<Details>,
        }
        #[derive(Deserialize)]
        struct Details {
            name: String,
        }

        let path = format!("/universes/v1/places/{place_id}/universe");
        let universe: Universe = self.get(&self.url("apis", &path), None).await?;
        let universe_id = universe.id.ok_or(WebError::NotFound)?;

        let path = format!("/v1/games?universeIds={universe_id}");
        let games: Games = self.get(&self.url("games", &path), None).await?;
        let details = games.data.into_iter().next().ok_or(WebError::NotFound)?;

        let path = format!(
            "/v1/places/gameicons?placeIds={place_id}&size=128x128&format=Png&isCircular=false"
        );
        // The game is usable without its icon, so a failure here isn't one.
        let icons = self.pictures(&path).await.unwrap_or_default();

        Ok(Game {
            place_id,
            universe_id,
            name: details.name,
            icon_url: icons.into_values().next(),
            servers: Vec::new(),
        })
    }

    /// The avatar pictures by user id. Unfinished ones are left out.
    pub async fn avatars(&self, user_ids: &[u64]) -> Result<HashMap<u64, String>, WebError> {
        let mut found = HashMap::new();
        for group in user_ids.chunks(100) {
            let ids: Vec<String> = group.iter().map(u64::to_string).collect();
            let path = format!(
                "/v1/users/avatar-headshot?userIds={}&size=150x150&format=Png&isCircular=false",
                ids.join(",")
            );
            found.extend(self.pictures(&path).await?);
        }
        Ok(found)
    }

    fn url(&self, host: &str, path: &str) -> String {
        match &self.base {
            Some(base) => format!("{base}{path}"),
            None => format!("https://{host}.roblox.com{path}"),
        }
    }

    async fn pictures(&self, path: &str) -> Result<HashMap<u64, String>, WebError> {
        #[derive(Deserialize)]
        struct Thumbnails {
            data: Vec<Thumbnail>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Thumbnail {
            target_id: u64,
            state: String,
            image_url: Option<String>,
        }

        let url = self.url("thumbnails", path);
        let thumbnails: Thumbnails = self.get(&url, None).await?;
        Ok(thumbnails
            .data
            .into_iter()
            .filter(|thumbnail| thumbnail.state == "Completed")
            .filter_map(|thumbnail| {
                let url = thumbnail.image_url.filter(|url| is_roblox_picture(url))?;
                Some((thumbnail.target_id, url))
            })
            .collect())
    }

    async fn get<T: DeserializeOwned>(
        &self,
        url: &str,
        session: Option<&mut Session>,
    ) -> Result<T, WebError> {
        read(self.send(self.client.get(url), session, &mut 0).await?).await
    }

    /// Sends a request, with the cookie if there is a session, and repeats it
    /// while Roblox says there were too many. `retries` counts those repeats.
    /// Quitting ends the wait for one, so that a new cookie gets saved in time.
    async fn send(
        &self,
        request: RequestBuilder,
        mut session: Option<&mut Session>,
        retries: &mut usize,
    ) -> Result<Response, WebError> {
        loop {
            let attempt = request.try_clone().expect("the body is not a stream");
            let response = self.send_once(attempt, session.as_deref_mut()).await?;
            match response.status() {
                StatusCode::TOO_MANY_REQUESTS => {
                    let asked = retry_after(response.headers());
                    let wait = wait_time(*retries, asked);
                    let wait = wait.ok_or(WebError::TooManyRequests(asked))?;
                    *retries += 1;
                    tokio::select! {
                        biased;
                        () = self.requests.closed() => {
                            return Err(WebError::TooManyRequests(asked));
                        }
                        () = self.wait(wait) => {}
                    }
                }
                _ => return Ok(response),
            }
        }
    }

    /// Sends a request, with the cookie if there is a session.
    async fn send_once(
        &self,
        mut request: RequestBuilder,
        session: Option<&mut Session>,
    ) -> Result<Response, WebError> {
        if let Some(session) = &session {
            request = request.header(COOKIE, session.header()?);
        }
        let mut response = request.send().await.map_err(|_| WebError::NoConnection)?;
        hide_secrets(response.headers_mut());
        if let Some(session) = session {
            // Any answer can replace the cookie, a refusal too.
            session.take_cookie(&response);
            if response.status() == StatusCode::UNAUTHORIZED {
                return Err(WebError::LoginExpired);
            }
        }
        Ok(response)
    }

    async fn wait(&self, time: Duration) {
        #[cfg(test)]
        if let Some(waited) = &self.waited {
            waited.lock().unwrap().push(time);
            return;
        }
        tokio::time::sleep(time).await;
    }
}

/// The cookie to send, which Roblox may replace along the way.
struct Session {
    cookie: Secret,
    replaced: bool,
}

impl Session {
    fn new(cookie: &Secret) -> Session {
        Session {
            cookie: cookie.clone(),
            replaced: false,
        }
    }

    fn header(&self) -> Result<HeaderValue, WebError> {
        let cookie = format!("{SESSION_COOKIE}={}", self.cookie.expose());
        // A cookie that can't even be sent is no login.
        let mut header = HeaderValue::from_str(&cookie).map_err(|_| WebError::LoginExpired)?;
        header.set_sensitive(true);
        Ok(header)
    }

    fn take_cookie(&mut self, response: &Response) {
        for header in response.headers().get_all(SET_COOKIE) {
            if let Some(cookie) = replacement(header) {
                self.cookie = cookie;
                self.replaced = true;
            }
        }
    }

    fn reply<T, E>(self, value: Result<T, E>) -> Reply<T, E> {
        Reply {
            value,
            new_session: self.replaced.then_some(self.cookie),
        }
    }
}

/// Marks what an answer holds of secrets, so that printing headers hides it.
fn hide_secrets(headers: &mut HeaderMap) {
    for (name, value) in headers.iter_mut() {
        if name == SET_COOKIE || name == CSRF_HEADER || name == TICKET_HEADER {
            value.set_sensitive(true);
        }
    }
}

/// The new session cookie a `Set-Cookie` header carries, if it does.
fn replacement(header: &HeaderValue) -> Option<Secret> {
    let cookie = Cookie::parse(header.to_str().ok()?).ok()?;
    let deleted = match cookie.max_age() {
        Some(age) => age.is_zero(),
        None => cookie
            .expires_datetime()
            .is_some_and(|at| at <= OffsetDateTime::now_utc()),
    };
    let ours = cookie.domain().is_none_or(|domain| {
        let domain = domain.to_ascii_lowercase();
        domain == "roblox.com" || domain.ends_with(".roblox.com")
    });
    let usable = cookie.name() == SESSION_COOKIE && !cookie.value().is_empty() && !deleted && ours;
    usable.then(|| Secret::new(cookie.value()))
}

/// How long to wait before repeat number `retry` (from 0), None after the last.
fn wait_time(retry: usize, asked: Option<Duration>) -> Option<Duration> {
    let usual = Duration::from_secs(*WAITS.get(retry)?);
    Some(
        asked
            .unwrap_or(usual)
            .min(Duration::from_secs(LONGEST_WAIT)),
    )
}

/// How long Roblox wants to have a break, if it says so in seconds.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?;
    value.parse().ok().map(Duration::from_secs)
}

fn is_roblox_picture(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && url
                .host_str()
                .is_some_and(|host| host == "rbxcdn.com" || host.ends_with(".rbxcdn.com"))
    })
}

async fn read<T: DeserializeOwned>(answer: Response) -> Result<T, WebError> {
    let status = answer.status();
    if status != StatusCode::OK {
        return Err(unexpected(status));
    }
    let body = answer.bytes().await.map_err(|_| WebError::NoConnection)?;
    serde_json::from_slice(&body).map_err(|_| unexpected(status))
}

fn unexpected(status: StatusCode) -> WebError {
    WebError::Unexpected(status.as_u16())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    const COOKIE: &str = "fake-test-cookie";
    const TICKET: &str = "/v1/authentication-ticket/";
    const WHO: &str = "/v1/users/authenticated";

    fn secret() -> Secret {
        Secret::new(COOKIE)
    }

    fn answer(status: u16) -> ResponseTemplate {
        ResponseTemplate::new(status)
    }

    fn ok(body: Value) -> ResponseTemplate {
        answer(200).set_body_json(body)
    }

    fn user() -> ResponseTemplate {
        ok(json!({"id": 7, "name": "tester", "displayName": "Tester"}))
    }

    fn ticket_answer() -> ResponseTemplate {
        answer(200).insert_header("rbx-authentication-ticket", "fake-ticket")
    }

    fn refused(token: &str) -> ResponseTemplate {
        answer(403).insert_header("x-csrf-token", token)
    }

    /// Answers the first matching request with the first answer and so on; the
    /// last one stays.
    async fn server(verb: &str, at: &str, answers: Vec<ResponseTemplate>) -> MockServer {
        let server = MockServer::start().await;
        let last = answers.len() - 1;
        for (index, response) in answers.into_iter().enumerate() {
            let mock = Mock::given(method(verb))
                .and(path(at))
                .respond_with(response);
            if index < last {
                mock.up_to_n_times(1).mount(&server).await;
            } else {
                mock.mount(&server).await;
            }
        }
        server
    }

    async fn mount_json(server: &MockServer, at: &str, body: Value) {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ok(body))
            .mount(server)
            .await;
    }

    async fn requests(server: &MockServer) -> Vec<Request> {
        server.received_requests().await.unwrap()
    }

    fn sent<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
        request.headers.get(name).map(|v| v.to_str().unwrap())
    }

    const ASK: &str = "/v1/users/9/request-friendship";

    #[tokio::test]
    async fn friendships_are_understood_as_numbers_and_as_names() {
        let server = MockServer::start().await;
        let statuses = json!({"data": [
            {"id": 1, "status": 0}, {"id": 2, "status": 1},
            {"id": 3, "status": "RequestSent"}, {"id": 4, "status": 3},
        ]});
        Mock::given(method("GET"))
            .and(path("/v1/users/7/friends/statuses"))
            .and(query_param("userIds", "1,2,3,4"))
            .and(header("cookie", ".ROBLOSECURITY=fake-test-cookie"))
            .respond_with(ok(statuses))
            .mount(&server)
            .await;

        let web = Web::with_base(&server.uri());
        let reply = web.friendships(&secret(), 7, &[1, 2, 3, 4]).await;

        let expected = [
            (1, Friendship::NotFriends),
            (2, Friendship::Friends),
            (3, Friendship::RequestSent),
            (4, Friendship::RequestReceived),
        ];
        assert_eq!(reply.value, Ok(HashMap::from(expected)));
    }

    #[tokio::test]
    async fn friendships_are_asked_for_in_groups_of_100() {
        let server = MockServer::start().await;
        let of = |id: u64| json!({"data": [{"id": id, "status": 1}]});
        for (id, last) in [(1, "100"), (101, "101")] {
            Mock::given(move |asked: &wiremock::Request| {
                asked.url.query().unwrap().ends_with(last)
            })
            .respond_with(ok(of(id)))
            .mount(&server)
            .await;
        }
        let others: Vec<u64> = (1..=101).collect();
        let web = Web::with_base(&server.uri());
        let reply = web.friendships(&secret(), 7, &others).await;

        let friends = [1, 101].map(|id| (id, Friendship::Friends));
        assert_eq!(reply.value, Ok(HashMap::from(friends)));
        assert_eq!(requests(&server).await.len(), 2);
    }

    #[tokio::test]
    async fn a_friend_request_repeats_with_the_csrf_token() {
        let good = ok(json!({"success": true, "isCaptchaRequired": false})).insert_header(
            "set-cookie",
            ".ROBLOSECURITY=new-cookie; domain=.roblox.com",
        );
        let server = server("POST", ASK, vec![refused("token-1"), good]).await;

        let web = Web::with_base(&server.uri());
        let reply = web.request_friendship(&secret(), 9).await;

        assert_eq!(reply.value, Ok(()));
        assert_eq!(reply.new_session, Some(Secret::new("new-cookie")));
        let requests = requests(&server).await;
        assert_eq!(requests.len(), 2);
        assert_eq!(sent(&requests[1], "x-csrf-token"), Some("token-1"));
        assert!(
            requests[1]
                .body
                .starts_with(b"{\"friendshipOriginSourceType\"")
        );
    }

    #[tokio::test]
    async fn a_friend_request_is_accepted() {
        let at = "/v1/users/9/accept-friend-request";
        let server = server("POST", at, vec![refused("token-1"), ok(json!({}))]).await;

        let web = Web::with_base(&server.uri());
        assert_eq!(web.accept_friendship(&secret(), 9).await.value, Ok(()));
    }

    #[tokio::test]
    async fn a_shared_server_is_looked_up() {
        const AT: &str = "/sharelinks/v1/resolve-link";
        let invite = |data| ok(json!({"privateServerInviteData": data}));
        let good = json!({"status": "Valid", "placeId": 1818, "linkCode": "0912"});
        let found = Some((1818, Secret::new("0912")));
        for (response, expected) in [
            (invite(good), Ok(found)),
            (invite(json!(null)), Ok(None)),
            (invite(json!({"placeId": 1818, "linkCode": null})), Ok(None)),
            (
                invite(json!({"placeId": 1818, "linkCode": "a&b"})),
                Ok(None),
            ),
            (ok(json!({})), Ok(None)),
            (answer(401), Err(AccountError::LoginExpired)),
            (answer(400), Err(AccountError::Refused)),
        ] {
            let server = server("POST", AT, vec![refused("token-1"), response]).await;
            let web = Web::with_base(&server.uri());
            let reply = web.shared_server(&secret(), &Secret::new("0a1b")).await;
            assert_eq!(reply.value, expected);
            let requests = requests(&server).await;
            assert_eq!(sent(&requests[1], "x-csrf-token"), Some("token-1"));
            let body: Value = serde_json::from_slice(&requests[1].body).unwrap();
            assert_eq!(body, json!({"linkId": "0a1b", "linkType": "Server"}));
        }
    }

    #[tokio::test]
    async fn why_a_friend_request_fails() {
        let error =
            |status, code| answer(status).set_body_json(json!({"errors": [{"code": code}]}));
        let captcha = ok(json!({"success": false, "isCaptchaRequired": true}));
        for (response, expected) in [
            (answer(429), AccountError::Limited(None)),
            (
                answer(429).insert_header("retry-after", "40"),
                AccountError::Limited(Some(Duration::from_secs(40))),
            ),
            (answer(401), AccountError::LoginExpired),
            (
                answer(403).insert_header("rblx-challenge-id", "x"),
                AccountError::HumanCheck,
            ),
            (error(403, 14), AccountError::HumanCheck),
            (captcha, AccountError::HumanCheck),
            (error(400, 5), AccountError::Refused),
            (ok(json!({"success": false})), AccountError::Refused),
            (refused("again and again"), AccountError::Refused),
            (answer(500), AccountError::Refused),
        ] {
            let server = server("POST", ASK, vec![response]).await;
            let web = Web::with_base(&server.uri());
            let reply = web.request_friendship(&secret(), 9).await;
            assert_eq!(reply.value, Err(expected));
            // At most the one with the token, never a repeat by itself.
            assert!(requests(&server).await.len() <= 2);
        }
    }

    #[test]
    fn real_requests_go_to_roblox_over_https() {
        let url = Web::new(Requests::default()).url("auth", TICKET);

        assert_eq!(url, "https://auth.roblox.com/v1/authentication-ticket/");
    }

    #[test]
    fn secret_headers_are_hidden() {
        let mut headers = HeaderMap::new();
        for name in ["set-cookie", CSRF_HEADER, TICKET_HEADER] {
            headers.insert(name, HeaderValue::from_static("very-secret"));
        }
        hide_secrets(&mut headers);

        let cookie = Session::new(&secret()).header().unwrap();
        let printed = format!("{headers:?} {cookie:?}");
        assert!(!printed.contains("very-secret"), "{printed}");
        assert!(!printed.contains(COOKIE), "{printed}");
    }

    #[tokio::test]
    async fn who_am_i_reads_the_account() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(WHO))
            .and(header("cookie", ".ROBLOSECURITY=fake-test-cookie"))
            .and(header("user-agent", "TandemLauncher"))
            .respond_with(user())
            .mount(&server)
            .await;

        let reply = Web::with_base(&server.uri()).who_am_i(&secret()).await;

        let account = Account {
            user_id: 7,
            name: "tester".into(),
            display_name: "Tester".into(),
            avatar_url: None,
            needs_login: false,
        };
        assert_eq!(reply.value, Ok(account));
        assert_eq!(reply.new_session, None);
    }

    #[tokio::test]
    async fn ticket_repeats_with_csrf_token() {
        let server = server("POST", TICKET, vec![refused("token-1"), ticket_answer()]).await;

        let reply = Web::with_base(&server.uri()).ticket(&secret()).await;

        assert_eq!(reply.value, Ok(Secret::new("fake-ticket")));
        let requests = requests(&server).await;
        assert_eq!(requests.len(), 2);
        assert_eq!(sent(&requests[0], "x-csrf-token"), None);
        assert_eq!(sent(&requests[1], "x-csrf-token"), Some("token-1"));
        for request in &requests {
            assert_eq!(sent(request, "referer"), Some("https://www.roblox.com/"));
            assert_eq!(
                sent(request, "cookie"),
                Some(".ROBLOSECURITY=fake-test-cookie")
            );
            assert_eq!(sent(request, "rbxauthenticationnegotiation"), None);
            assert_eq!(sent(request, "content-length"), Some("0"));
        }
    }

    #[tokio::test]
    async fn ticket_adds_negotiation_after_a_second_refusal() {
        let answers = vec![refused("token-1"), refused("token-2"), ticket_answer()];
        let server = server("POST", TICKET, answers).await;

        let reply = Web::with_base(&server.uri()).ticket(&secret()).await;
        assert!(reply.value.is_ok());

        let requests = requests(&server).await;
        assert_eq!(requests.len(), 3);
        assert_eq!(sent(&requests[2], "x-csrf-token"), Some("token-2"));
        assert_eq!(
            sent(&requests[2], "rbxauthenticationnegotiation"),
            Some("1")
        );
    }

    #[tokio::test]
    async fn ticket_gives_up_when_still_refused() {
        let server = server("POST", TICKET, vec![refused("token")]).await;

        let reply = Web::with_base(&server.uri()).ticket(&secret()).await;

        assert_eq!(reply.value.unwrap_err(), WebError::Unexpected(403));
        assert_eq!(reply.new_session, None);
        assert_eq!(requests(&server).await.len(), 3);
    }

    #[tokio::test]
    async fn ticket_without_header_is_unexpected() {
        let server = server("POST", TICKET, vec![answer(200)]).await;

        let reply = Web::with_base(&server.uri()).ticket(&secret()).await;

        assert_eq!(reply.value.unwrap_err(), WebError::Unexpected(200));
        assert_eq!(reply.new_session, None);
    }

    #[tokio::test]
    async fn expired_login_is_reported() {
        let server = server("GET", WHO, vec![answer(401)]).await;

        let reply = Web::with_base(&server.uri()).who_am_i(&secret()).await;

        assert_eq!(reply.value.unwrap_err(), WebError::LoginExpired);
        assert_eq!(reply.new_session, None);
    }

    #[tokio::test]
    async fn unknown_place_is_not_found() {
        let server = MockServer::start().await;
        let at = "/universes/v1/places/5/universe";
        mount_json(&server, at, json!({"universeId": null})).await;

        let result = Web::with_base(&server.uri()).game(5).await;

        assert_eq!(result.unwrap_err(), WebError::NotFound);
    }

    /// A client that notes its waits instead of sitting them out.
    fn hasty(server: &MockServer) -> Web {
        Web {
            waited: Some(Default::default()),
            ..Web::with_base(&server.uri())
        }
    }

    fn waits(web: &Web) -> Vec<u64> {
        let waited = web.waited.as_ref().unwrap().lock().unwrap();
        waited.iter().map(Duration::as_secs).collect()
    }

    #[tokio::test]
    async fn waits_and_retries_when_told_to() {
        let server = server("GET", WHO, vec![answer(429), answer(429), user()]).await;

        let web = hasty(&server);
        let reply = web.who_am_i(&secret()).await;

        assert_eq!(reply.value.unwrap().user_id, 7);
        assert_eq!(requests(&server).await.len(), 3);
        assert_eq!(waits(&web), [2, 5]);
    }

    #[tokio::test]
    async fn waits_as_long_as_retry_after_says() {
        let told = answer(429).insert_header("retry-after", "7");
        let server = server("GET", WHO, vec![told, user()]).await;

        let web = hasty(&server);
        let reply = web.who_am_i(&secret()).await;

        assert!(reply.value.is_ok());
        assert_eq!(waits(&web), [7]);
    }

    #[tokio::test]
    async fn a_ticket_is_not_asked_for_again_when_there_were_too_many() {
        for asked in [None, Some(40)] {
            let mut told = answer(429);
            if let Some(asked) = asked {
                told = told.insert_header("retry-after", asked.to_string().as_str());
            }
            let answers = vec![refused("token-1"), told, ticket_answer()];
            let server = server("POST", TICKET, answers).await;

            let web = hasty(&server);
            let reply = web.ticket(&secret()).await;

            let asked = asked.map(Duration::from_secs);
            assert_eq!(reply.value, Err(WebError::TooManyRequests(asked)));
            assert_eq!(requests(&server).await.len(), 2);
            assert!(waits(&web).is_empty());
        }
    }

    #[tokio::test]
    async fn gives_up_after_three_retries() {
        let server = server("GET", WHO, vec![answer(429)]).await;

        let web = hasty(&server);
        let reply = web.who_am_i(&secret()).await;

        assert_eq!(reply.value.unwrap_err(), WebError::TooManyRequests(None));
        assert_eq!(reply.new_session, None);
        assert_eq!(requests(&server).await.len(), 4);
        assert_eq!(waits(&web), [2, 5, 10]);
    }

    #[test]
    fn waits_grow_and_follow_retry_after() {
        let seconds = |retry, after: Option<&str>| {
            let after = after.map(|after| after.parse().unwrap());
            let headers = after.map(|after| HeaderMap::from_iter([(RETRY_AFTER, after)]));
            let asked = headers.and_then(|headers| retry_after(&headers));
            wait_time(retry, asked).map(|wait| wait.as_secs())
        };

        assert_eq!(seconds(0, None), Some(2));
        assert_eq!(seconds(1, None), Some(5));
        assert_eq!(seconds(2, None), Some(10));
        assert_eq!(seconds(0, Some("7")), Some(7));
        assert_eq!(seconds(0, Some("3600")), Some(30));
        assert_eq!(seconds(1, Some("Wed, 21 Oct 2026 07:28:00 GMT")), Some(5));
        assert_eq!(seconds(3, None), None);
        assert_eq!(seconds(3, Some("1")), None);
    }

    #[tokio::test]
    async fn new_cookie_in_answer_is_returned() {
        let response = user().append_header(
            "set-cookie",
            ".ROBLOSECURITY=new; Domain=.roblox.com; Expires=Tue, 01-Jan-2036 00:00:00 GMT; Path=/; HttpOnly",
        );
        let server = server("GET", WHO, vec![response]).await;

        let reply = Web::with_base(&server.uri()).who_am_i(&secret()).await;

        assert!(reply.value.is_ok());
        assert_eq!(reply.new_session, Some(Secret::new("new")));
    }

    #[tokio::test]
    async fn new_cookie_from_a_refusal_is_used_and_returned() {
        let refusal = refused("token").append_header("set-cookie", ".ROBLOSECURITY=new");
        let server = server("POST", TICKET, vec![refusal, ticket_answer()]).await;

        let reply = Web::with_base(&server.uri()).ticket(&secret()).await;

        assert!(reply.value.is_ok());
        assert_eq!(reply.new_session, Some(Secret::new("new")));
        let requests = requests(&server).await;
        assert_eq!(sent(&requests[1], "cookie"), Some(".ROBLOSECURITY=new"));
    }

    #[tokio::test]
    async fn useless_cookies_are_ignored() {
        let mut response = user();
        for cookie in [
            ".ROBLOSECURITY=; Domain=.roblox.com",
            ".ROBLOSECURITY=gone; Max-Age=0",
            ".ROBLOSECURITY=gone; Expires=Thu, 01-Jan-1970 00:00:00 GMT",
            ".ROBLOSECURITY=foreign; Domain=example.com",
            ".ROBLOSECURITY=foreign; Domain=notroblox.com",
            "other=value",
        ] {
            response = response.append_header("set-cookie", cookie);
        }
        let server = server("GET", WHO, vec![response]).await;

        let reply = Web::with_base(&server.uri()).who_am_i(&secret()).await;

        assert!(reply.value.is_ok());
        assert_eq!(reply.new_session, None);
    }

    fn new_cookie(response: ResponseTemplate, value: &str) -> ResponseTemplate {
        response.append_header("set-cookie", format!(".ROBLOSECURITY={value}").as_str())
    }

    #[tokio::test]
    async fn new_cookie_survives_giving_up() {
        let answers = vec![
            new_cookie(answer(429), "first"),
            new_cookie(answer(429), "second"),
            answer(429),
        ];
        let server = server("GET", WHO, answers).await;

        let reply = hasty(&server).who_am_i(&secret()).await;

        assert_eq!(reply.value, Err(WebError::TooManyRequests(None)));
        assert_eq!(reply.new_session, Some(Secret::new("second")));
        let requests = requests(&server).await;
        assert_eq!(sent(&requests[3], "cookie"), Some(".ROBLOSECURITY=second"));
    }

    #[tokio::test]
    async fn new_cookie_survives_a_failed_answer() {
        for (response, error) in [
            (answer(401), WebError::LoginExpired),
            (answer(403), WebError::Unexpected(403)),
            (answer(500), WebError::Unexpected(500)),
            (
                answer(200).set_body_string("<html>"),
                WebError::Unexpected(200),
            ),
        ] {
            let server = server("GET", WHO, vec![new_cookie(response, "new")]).await;

            let reply = Web::with_base(&server.uri()).who_am_i(&secret()).await;

            assert_eq!(reply.value, Err(error));
            assert_eq!(reply.new_session, Some(Secret::new("new")), "{error:?}");
        }
    }

    #[tokio::test]
    async fn new_cookie_survives_a_failed_ticket() {
        for (answers, error) in [
            (
                vec![new_cookie(answer(200), "new")],
                WebError::Unexpected(200),
            ),
            (
                vec![new_cookie(refused("token"), "new"), answer(401)],
                WebError::LoginExpired,
            ),
            (
                vec![new_cookie(refused("token"), "new"), refused("token")],
                WebError::Unexpected(403),
            ),
            (
                vec![new_cookie(answer(403), "new")],
                WebError::Unexpected(403),
            ),
        ] {
            let server = server("POST", TICKET, answers).await;

            let reply = Web::with_base(&server.uri()).ticket(&secret()).await;

            assert_eq!(reply.value, Err(error));
            assert_eq!(reply.new_session, Some(Secret::new("new")), "{error:?}");
        }
    }

    #[tokio::test]
    async fn quitting_asks_for_no_ticket_again_and_keeps_the_new_cookie() {
        let answers = vec![new_cookie(refused("token"), "new"), ticket_answer()];
        let server = server("POST", TICKET, answers).await;
        let web = Web::with_base(&server.uri());
        web.requests.close();

        let reply = web.ticket(&secret()).await;

        assert_eq!(reply.value, Err(WebError::Unexpected(403)));
        assert_eq!(reply.new_session, Some(Secret::new("new")));
        assert_eq!(requests(&server).await.len(), 1);
    }

    #[tokio::test]
    async fn new_cookie_survives_a_lost_connection() {
        let slow = ticket_answer().set_delay(Duration::from_secs(3));
        let server = server(
            "POST",
            TICKET,
            vec![new_cookie(refused("token"), "new"), slow],
        )
        .await;
        let web = Web::build(Some(&server.uri()), Duration::from_secs(1));

        let reply = web.ticket(&secret()).await;

        assert_eq!(reply.value, Err(WebError::NoConnection));
        assert_eq!(reply.new_session, Some(Secret::new("new")));
    }

    #[tokio::test]
    async fn does_not_follow_redirects_with_cookie() {
        let elsewhere = server("GET", "/", vec![user()]).await;
        let redirect = answer(302).insert_header("location", elsewhere.uri().as_str());
        let server = server("GET", WHO, vec![redirect]).await;

        let reply = Web::with_base(&server.uri()).who_am_i(&secret()).await;

        assert_eq!(reply.value.unwrap_err(), WebError::Unexpected(302));
        assert_eq!(reply.new_session, None);
        assert!(requests(&elsewhere).await.is_empty());
    }

    #[tokio::test]
    async fn unreadable_answer_is_unexpected() {
        let server = server("GET", WHO, vec![answer(200).set_body_string("<html>")]).await;

        let reply = Web::with_base(&server.uri()).who_am_i(&secret()).await;

        assert_eq!(reply.value.unwrap_err(), WebError::Unexpected(200));
        assert_eq!(reply.new_session, None);
    }

    #[tokio::test]
    async fn slow_answer_is_no_connection() {
        let slow = user().set_delay(Duration::from_secs(1));
        let server = server("GET", WHO, vec![slow]).await;
        let web = Web::build(Some(&server.uri()), Duration::from_millis(100));

        let reply = web.who_am_i(&secret()).await;

        assert_eq!(reply.value.unwrap_err(), WebError::NoConnection);
        assert_eq!(reply.new_session, None);
    }

    async fn game_server(picture: Value) -> MockServer {
        let server = MockServer::start().await;
        let universe = "/universes/v1/places/1818/universe";
        mount_json(&server, universe, json!({"universeId": 13058})).await;
        Mock::given(method("GET"))
            .and(path("/v1/games"))
            .and(query_param("universeIds", "13058"))
            .respond_with(ok(json!({"data": [{"name": "Crossroads"}]})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/places/gameicons"))
            .and(query_param("placeIds", "1818"))
            .respond_with(ok(json!({"data": [picture]})))
            .mount(&server)
            .await;
        server
    }

    fn picture(id: u64, state: &str, url: &str) -> Value {
        json!({"targetId": id, "state": state, "imageUrl": url})
    }

    #[tokio::test]
    async fn game_is_read_without_the_cookie() {
        let url = "https://tr.rbxcdn.com/icon.png";
        let server = game_server(picture(1818, "Completed", url)).await;

        let game = Web::with_base(&server.uri()).game(1818).await.unwrap();

        let expected = Game {
            place_id: 1818,
            universe_id: 13058,
            name: "Crossroads".into(),
            icon_url: Some(url.into()),
            servers: Vec::new(),
        };
        assert_eq!(game, expected);
        let requests = requests(&server).await;
        assert_eq!(requests.len(), 3);
        assert!(requests.iter().all(|r| sent(r, "cookie").is_none()));
    }

    #[tokio::test]
    async fn unusable_game_icon_is_left_out() {
        for picture in [
            picture(1818, "Pending", "https://tr.rbxcdn.com/icon.png"),
            picture(1818, "Completed", "http://tr.rbxcdn.com/icon.png"),
            picture(1818, "Completed", "https://evilrbxcdn.com/icon.png"),
            picture(1818, "Completed", "https://rbxcdn.com.example.com/icon.png"),
            json!({"targetId": 1818, "state": "Blocked", "imageUrl": null}),
        ] {
            let server = game_server(picture.clone()).await;

            let game = Web::with_base(&server.uri()).game(1818).await.unwrap();

            assert_eq!(game.icon_url, None, "{picture}");
        }
    }

    #[tokio::test]
    async fn avatars_are_asked_for_in_groups_of_100() {
        let server = MockServer::start().await;
        let pictures = json!({"data": [
            picture(1, "Completed", "https://tr.rbxcdn.com/1.png"),
            picture(2, "Pending", "https://tr.rbxcdn.com/2.png"),
        ]});
        mount_json(&server, "/v1/users/avatar-headshot", pictures).await;
        let web = Web::with_base(&server.uri());

        assert!(web.avatars(&[]).await.unwrap().is_empty());
        assert!(requests(&server).await.is_empty());

        let ids: Vec<u64> = (1..=101).collect();
        let found = web.avatars(&ids).await.unwrap();

        let only = HashMap::from([(1, "https://tr.rbxcdn.com/1.png".to_string())]);
        assert_eq!(found, only);
        let asked: Vec<usize> = requests(&server)
            .await
            .iter()
            .map(|r| {
                assert!(sent(r, "cookie").is_none());
                let (_, ids) = r.url.query_pairs().find(|(k, _)| k == "userIds").unwrap();
                ids.split(',').count()
            })
            .collect();
        assert_eq!(asked, [100, 1]);
    }

    #[tokio::test]
    #[ignore = "asks the real Roblox, needs a network"]
    async fn real_public_game() {
        let game = Web::new(Requests::default()).game(1818).await.unwrap();

        assert_eq!(game.name, "Crossroads");
        assert!(game.icon_url.is_some());
    }
}
