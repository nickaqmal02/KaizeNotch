// "Share my report": a read-only copy of the habit report on the web, through the same service as
// StudyNotch on the Mac (ApexAgent/cloud: Lambda Function URL + S3 + CloudFront).
//
// No account: the first time, the service gives this computer a public share id (it goes in the link)
// and a private secret. The secret lives in the system's credential store (Windows Credential Manager,
// macOS Keychain); the share id and link live in share.json next to the data. Every upload sends the
// secret; the server keeps only its hash. The report summary is sent, with the newest sessions if the
// owner leaves that switch on; only when something changed, a few seconds apart at most.

use crate::report;
use crate::store::{write_atomic, Store};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

pub const KEYRING_SERVICE: &str = "KaizeNotch.share";
// The shortest time between two uploads. The service refuses anything under 10 seconds, so a little
// over that: a tick shows on the web within seconds, and several quick changes (five prayers ticked
// in a row) go up together in the next upload instead of one each.
pub const MIN_INTERVAL_SECS: i64 = 12;

const FILE: &str = "share.json";
// Stop was pressed and the service has not confirmed it yet. A file of its own, so that an older version
// of the app finds no share.json and does not start updating the page again.
const STOPPING_FILE: &str = "share-stopping.json";
// cloud/stack.py: the service deletes a report 90 days after its last update
const BY_ITSELF: &str = "It goes offline by itself 90 days after its last update.";
const CANNOT_READ: &str = "The page is online but cannot be updated: KaizeNotch could not read the link's key from the system credential store.";

// Where the share service lives. KAIZENOTCH_API overrides it (testing); https only, or a local server.
pub const DEFAULT_API: &str =
    "https://hsjsnyta2wxq6c5xrbgefn5jde0yqonm.lambda-url.ap-southeast-1.on.aws/";

pub fn api_url() -> Option<String> {
    let url = std::env::var("KAIZENOTCH_API").unwrap_or_else(|_| DEFAULT_API.to_string());
    allowed_api(&url).then(|| url.trim_end_matches('/').to_string())
}

// https anywhere, or plain http only to this computer (exactly 127.0.0.1, not a look-alike host name)
pub fn allowed_api(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    let Some(rest) = url.strip_prefix("http://127.0.0.1") else {
        return false;
    };
    rest.is_empty() || rest.starts_with('/') || rest.starts_with(':')
}

// The saved link is opened in the browser and copied for other people, and share.json is a plain file
// that another program could have changed. So only a web address that ends in /r/<this share's id> is
// ever handed on: never a file, a script or another program's own kind of address.
pub fn allowed_link(url: &str, share_id: &str) -> bool {
    !share_id.is_empty()
        && share_id.chars().all(|c| c.is_ascii_alphanumeric())
        && allowed_api(url)
        && url.chars().all(|c| c.is_ascii_graphic())
        && url.ends_with(&format!("/r/{share_id}"))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Saved {
    share_id: String,
    url: String,
    last_upload: Option<DateTime<Utc>>,
    last_hash: Option<String>,
    // also show what is running right now on the page (the owner can turn this off)
    #[serde(default = "yes")]
    live: bool,
    // also share the list of sessions with their start and end times (the owner can turn this off)
    #[serde(default = "yes")]
    sessions: bool,
}

fn yes() -> bool {
    true
}

// What the tray menu shows
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum View {
    Off,
    Working,
    On {
        url: String,
        last_upload: Option<DateTime<Utc>>,
    },
    // Stop was pressed, but the page may still be online
    Stopping {
        url: String,
    },
}

pub struct Share {
    api: String,
    folder: PathBuf,
    client: reqwest::Client,
    keys: Box<dyn Keys>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    saved: Option<Saved>,
    working: bool,
    pending: bool,
    pub last_error: Option<String>,
    now_latest: Option<serde_json::Value>, // the newest "doing now" status not sent yet
    now_busy: bool,
    stopping: bool,     // no uploads any more; the page is going offline
    stop_unsaved: bool, // ...but the next launch will not know it
    stop_busy: bool,
    stop_tries: u32,
    retrying: bool, // the loop that tries again is running
}

#[derive(Debug)]
pub enum ShareError {
    BadReply,
    Keychain,
    Gone,
    WrongKey,
    TooBig,
    TooSoon,
    Server(u16),
    Network,
}

impl ShareError {
    pub fn message(&self) -> String {
        match self {
            ShareError::BadReply => "The share service replied with something unexpected.".into(),
            ShareError::Keychain => {
                "Could not save the link's key in the system credential store.".into()
            }
            ShareError::Gone => "This link is no longer active.".into(),
            ShareError::WrongKey => "The share service does not accept this link's key.".into(),
            ShareError::TooBig => "Your report is too large to share.".into(),
            ShareError::TooSoon => "Uploaded very recently; it will try again shortly.".into(),
            ShareError::Server(c) => {
                format!("The share service had a problem ({c}). It will try again later.")
            }
            ShareError::Network => {
                "Could not reach the share service. Check your internet and try again.".into()
            }
        }
    }
}

// What came of reading the link's key. Only Missing means that this computer cannot have it.
#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    Found(String),
    Missing,
    Refused, // the store did not answer: the key is still there
}

// Where the key is kept: the system's credential store, or (in tests) memory
pub trait Keys: Send + Sync {
    fn save(&self, share_id: &str, secret: &str) -> bool;
    fn read(&self, share_id: &str) -> Key;
    fn delete(&self, share_id: &str);
}

pub struct CredentialStore;

impl Keys for CredentialStore {
    fn save(&self, share_id: &str, secret: &str) -> bool {
        keyring::Entry::new(KEYRING_SERVICE, share_id)
            .and_then(|e| e.set_password(secret))
            .is_ok()
    }
    fn read(&self, share_id: &str) -> Key {
        match keyring::Entry::new(KEYRING_SERVICE, share_id).and_then(|e| e.get_password()) {
            Ok(secret) => Key::Found(secret),
            Err(keyring::Error::NoEntry) => Key::Missing,
            Err(_) => Key::Refused,
        }
    }
    fn delete(&self, share_id: &str) {
        if let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, share_id) {
            let _ = e.delete_credential();
        }
    }
}

impl Inner {
    // Is this still the link that is on? (asked after every wait: Stop may have been pressed meanwhile)
    fn still_on(&self, share_id: &str) -> bool {
        !self.stopping && self.saved.as_ref().is_some_and(|s| s.share_id == share_id)
    }
}

impl Share {
    pub fn new(api: String, folder: PathBuf) -> Share {
        Share::with_keys(api, folder, Box::new(CredentialStore))
    }

    fn with_keys(api: String, folder: PathBuf, keys: Box<dyn Keys>) -> Share {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        let load = |file: &str| {
            std::fs::read_to_string(folder.join(file))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .filter(|s: &Saved| allowed_link(&s.url, &s.share_id))
        };
        let left = load(STOPPING_FILE);
        let stopping = left.is_some();
        let found = left.or_else(|| load(FILE)).map(|s| {
            let key = keys.read(&s.share_id);
            (s, key)
        });
        // No key at all: the files came from another computer, and that one looks after its page
        let found = found.filter(|(_, key)| *key != Key::Missing);
        let refused = matches!(found, Some((_, Key::Refused)));
        let last_error = if stopping && found.is_none() {
            Some(format!("Sharing was being stopped, but the link's key is not on this computer, so KaizeNotch cannot take the page down from here. {BY_ITSELF}"))
        } else {
            (refused && !stopping).then(|| CANNOT_READ.to_string())
        };
        Share {
            api,
            folder,
            client,
            keys,
            inner: Mutex::new(Inner {
                stopping: stopping && found.is_some(),
                saved: found.map(|(s, _)| s),
                last_error,
                ..Inner::default()
            }),
        }
    }

    pub fn view(&self) -> View {
        let i = self.inner.lock().unwrap();
        if i.working {
            return View::Working;
        }
        match &i.saved {
            Some(s) if i.stopping => View::Stopping { url: s.url.clone() },
            Some(s) => View::On {
                url: s.url.clone(),
                last_upload: s.last_upload,
            },
            None => View::Off,
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.lock().unwrap().last_error.clone()
    }
    pub fn is_on(&self) -> bool {
        let i = self.inner.lock().unwrap();
        i.saved.is_some() && !i.stopping
    }
    pub fn link(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .map(|s| s.url.clone())
    }

    // The link and its key while sharing is on; None once Stop was pressed
    fn secret(&self) -> Option<(Saved, String)> {
        let saved = {
            let i = self.inner.lock().unwrap();
            i.saved.clone().filter(|_| !i.stopping)?
        };
        match self.keys.read(&saved.share_id) {
            Key::Found(secret) => Some((saved, secret)),
            _ => None,
        }
    }

    // Called with the lock held, so a slower upload can never write over what Stop has just written.
    // One file at a time: the other one is about an earlier link, or about this one before Stop was
    // pressed, and goes only once this one is safely there. false: it could not be saved.
    fn persist(&self, i: &Inner) -> bool {
        let Some(text) = i
            .saved
            .as_ref()
            .and_then(|s| serde_json::to_string_pretty(s).ok())
        else {
            return false;
        };
        let (file, other) = if i.stopping {
            (STOPPING_FILE, FILE)
        } else {
            (FILE, STOPPING_FILE)
        };
        let saved = write_atomic(&self.folder.join(file), text.as_bytes()).is_ok();
        if saved {
            let _ = std::fs::remove_file(self.folder.join(other));
        }
        saved
    }

    fn forget(&self, i: &mut Inner) {
        if let Some(s) = i.saved.take() {
            self.keys.delete(&s.share_id);
        }
        i.stopping = false;
        i.stop_tries = 0;
        for file in [FILE, STOPPING_FILE] {
            let _ = std::fs::remove_file(self.folder.join(file));
        }
    }

    // One retry after a gateway error or a dropped connection: the service's first reply after a quiet
    // spell can time out while it wakes up
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Vec<u8>,
        auth: Option<(&str, &str)>,
    ) -> Result<serde_json::Value, ShareError> {
        // the speed log gets each try's own time ("share report": never the link's id)
        let what = format!("{method} share/{path}");
        let started = std::time::Instant::now();
        let first = self
            .call_once(method.clone(), path, body.clone(), auth)
            .await;
        crate::speed::since(
            &self.folder,
            &what,
            started,
            !matches!(first, Err(ShareError::Network)),
        );
        match first {
            Err(ShareError::Network) | Err(ShareError::Server(502..=504)) => {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let started = std::time::Instant::now();
                let again = self.call_once(method, path, body, auth).await;
                crate::speed::since(
                    &self.folder,
                    &what,
                    started,
                    !matches!(again, Err(ShareError::Network)),
                );
                again
            }
            other => other,
        }
    }

    async fn call_once(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Vec<u8>,
        auth: Option<(&str, &str)>,
    ) -> Result<serde_json::Value, ShareError> {
        let mut req = self
            .client
            .request(method, format!("{}/{}", self.api, path))
            .header("Content-Type", "application/json")
            .body(body);
        if let Some((id, secret)) = auth {
            req = req
                .header("Authorization", format!("Bearer {secret}"))
                .header("X-Share-Id", id);
        }
        let resp = req.send().await.map_err(|_| ShareError::Network)?;
        match resp.status().as_u16() {
            200..=299 => Ok(resp.json().await.unwrap_or(serde_json::Value::Null)),
            404 => Err(ShareError::Gone),
            // Only the service's own no counts. AWS in front of it can answer 403 too, and that passes.
            403 => {
                let said: serde_json::Value = resp.json().await.unwrap_or_default();
                Err(if said["error"] == "wrong key" {
                    ShareError::WrongKey
                } else {
                    ShareError::Server(403)
                })
            }
            413 => Err(ShareError::TooBig),
            429 => Err(ShareError::TooSoon),
            c => Err(ShareError::Server(c)),
        }
    }

    // Turn sharing on: register, keep the secret, upload the first copy
    pub async fn start(&self) {
        {
            let mut i = self.inner.lock().unwrap();
            if i.working || i.saved.is_some() {
                return;
            }
            i.working = true;
            i.last_error = None;
        }
        let result = async {
            let body = serde_json::to_vec(
                &serde_json::json!({"app": "kaizenotch", "version": env!("CARGO_PKG_VERSION")}),
            )
            .unwrap();
            let reply = self
                .call(reqwest::Method::POST, "register", body, None)
                .await?;
            let (Some(id), Some(secret), Some(url)) = (
                reply["shareId"].as_str(),
                reply["secret"].as_str(),
                reply["url"].as_str(),
            ) else {
                return Err(ShareError::BadReply);
            };
            if !allowed_link(url, id) {
                return Err(ShareError::BadReply);
            }
            if !self.keys.save(id, secret) {
                return Err(ShareError::Keychain);
            }
            let saved = Saved {
                share_id: id.into(),
                url: url.into(),
                last_upload: None,
                last_hash: None,
                live: true,
                sessions: true,
            };
            let mut i = self.inner.lock().unwrap();
            i.saved = Some(saved);
            self.persist(&i);
            Ok(())
        }
        .await;
        self.inner.lock().unwrap().working = false;
        match result {
            Ok(()) => {
                self.upload(true).await;
            }
            Err(e) => self.inner.lock().unwrap().last_error = Some(e.message()),
        }
    }

    // Turn sharing off. Nothing is sent from now on. The link's key is kept until the service says that
    // the page is gone; until then this is tried again and again (keep_stopping in lib.rs), also after
    // the app was closed. Pressed again: tries now.
    pub async fn stop(&self) {
        {
            let mut i = self.inner.lock().unwrap();
            if i.saved.is_none() {
                return;
            }
            i.stopping = true;
            i.now_latest = None;
            i.last_error = None;
            i.stop_unsaved = !self.persist(&i);
        }
        self.finish_stopping().await;
    }

    pub async fn finish_stopping(&self) {
        let saved = {
            let mut i = self.inner.lock().unwrap();
            let Some(saved) = i.saved.clone().filter(|_| i.stopping && !i.stop_busy) else {
                return;
            };
            i.stop_busy = true;
            saved
        };
        // (gone, what to say)
        let (gone, say) = match self.keys.read(&saved.share_id) {
            Key::Missing => (true, Some(format!("The link's key is gone, so KaizeNotch cannot take the page down. {BY_ITSELF}"))),
            Key::Refused => (false, Some("The page is still online: KaizeNotch could not read the link's key from the system credential store. It keeps trying.".to_string())),
            Key::Found(secret) => {
                let auth = Some((saved.share_id.as_str(), secret.as_str()));
                match self
                    .call(reqwest::Method::POST, "stop", b"{}".to_vec(), auth)
                    .await
                {
                    Ok(_) | Err(ShareError::Gone) => (true, None),
                    Err(ShareError::WrongKey) => (true, Some(format!("The share service does not accept this link's key, so KaizeNotch cannot take the page down. {BY_ITSELF}"))),
                    Err(_) => (false, Some("The page is still online: the share service could not be reached. KaizeNotch keeps trying until it is gone.".to_string())),
                }
            }
        };
        let mut i = self.inner.lock().unwrap();
        i.stop_busy = false;
        i.last_error = say;
        if gone {
            self.forget(&mut i);
        } else {
            i.stop_tries += 1;
            if i.stop_unsaved {
                if let Some(say) = i.last_error.as_mut() {
                    say.push_str(
                        " Keep KaizeNotch open until then: it could not save this on your disk.",
                    );
                }
            }
        }
    }

    pub fn is_stopping(&self) -> bool {
        self.inner.lock().unwrap().stopping
    }

    // One loop at a time tries again. true: the caller is that loop, until next_try() says None.
    pub fn claim_retry(&self) -> bool {
        let mut i = self.inner.lock().unwrap();
        i.stopping && !std::mem::replace(&mut i.retrying, true)
    }

    // How long to wait before the next try: half a minute, then longer, five minutes at most
    pub fn next_try(&self) -> Option<Duration> {
        let mut i = self.inner.lock().unwrap();
        if !i.stopping {
            i.retrying = false;
            return None;
        }
        Some(Duration::from_secs(
            (30u64 << i.stop_tries.saturating_sub(1).min(4)).min(300),
        ))
    }

    // Upload when the report changed. Returns how long to wait before trying again, if it is too soon.
    pub async fn upload(&self, force: bool) -> Option<Duration> {
        let (saved, secret) = self.secret()?;
        let data = report::json_bytes_shared(&Store::new(&self.folder), saved.sessions);
        let hash = format!("{:x}", Sha256::digest(&data));
        if !force {
            if saved.last_hash.as_deref() == Some(hash.as_str()) {
                return None;
            } // nothing new to show
            if let Some(last) = saved.last_upload {
                let age = (Utc::now() - last).num_seconds();
                if age < MIN_INTERVAL_SECS {
                    return Some(Duration::from_secs((MIN_INTERVAL_SECS - age).max(5) as u64));
                }
            }
        }
        match self
            .call(
                reqwest::Method::PUT,
                "report",
                data,
                Some((&saved.share_id, &secret)),
            )
            .await
        {
            // Only these two: a switch flipped, or Stop pressed, during the upload must stay that way
            Ok(_) => {
                let mut i = self.inner.lock().unwrap();
                if i.still_on(&saved.share_id) {
                    if let Some(s) = i.saved.as_mut() {
                        s.last_upload = Some(Utc::now());
                        s.last_hash = Some(hash);
                    }
                    self.persist(&i);
                    i.last_error = None;
                }
                None
            }
            Err(ShareError::Gone) => {
                let mut i = self.inner.lock().unwrap();
                if i.still_on(&saved.share_id) {
                    self.forget(&mut i);
                    i.last_error = Some(
                        "This link was stopped on the server. Turn sharing on again for a new link."
                            .into(),
                    );
                }
                None
            }
            Err(ShareError::TooSoon) => Some(Duration::from_secs(30)),
            Err(e) => {
                let mut i = self.inner.lock().unwrap();
                if i.still_on(&saved.share_id) {
                    i.last_error = Some(e.message());
                }
                None
            }
        }
    }

    // ---- "doing now": a tiny status the open page reads every few seconds ----

    pub fn live(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .is_some_and(|s| s.live)
    }

    pub fn sessions(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .is_some_and(|s| s.sessions)
    }

    // The next upload carries the session list, or leaves it out
    pub fn set_sessions(&self, on: bool) {
        let mut i = self.inner.lock().unwrap();
        if let Some(s) = i.saved.as_mut() {
            s.sessions = on;
        }
        self.persist(&i);
    }

    // Turning it off also clears what the page shows
    pub async fn set_live(&self, on: bool) {
        if !on {
            let _ = self.send_now(serde_json::json!({"state": "idle"})).await;
        }
        let mut i = self.inner.lock().unwrap();
        if let Some(s) = i.saved.as_mut() {
            s.live = on;
        }
        self.persist(&i);
    }

    // What is running now (or {"state":"idle"}). Only when sharing is on and the owner allows it.
    // false = it could not be delivered (true also when there was nothing to do).
    pub async fn now(&self, status: serde_json::Value) -> bool {
        if self.live() {
            self.send_now(status).await
        } else {
            true
        }
    }

    // The newest status wins: if several arrive while one is being sent, only the last goes out next.
    async fn send_now(&self, status: serde_json::Value) -> bool {
        {
            let mut i = self.inner.lock().unwrap();
            i.now_latest = Some(status);
            if i.now_busy {
                return true; // the sender that is already running takes it
            }
            i.now_busy = true;
        }
        let (mut tries, mut delivered) = (0, true);
        loop {
            // taking the next one and stepping down happen under one lock, so none is left behind
            let next = {
                let mut i = self.inner.lock().unwrap();
                let next = i.now_latest.take();
                if next.is_none() {
                    i.now_busy = false;
                }
                next
            };
            let Some(status) = next else { break };
            let Some((saved, secret)) = self.secret() else {
                self.inner.lock().unwrap().now_busy = false;
                return false;
            };
            let body = serde_json::to_vec(&status).unwrap_or_default();
            // `call` tries once more after a dropped connection or a gateway error (a service that
            // was asleep often fails its first reply)
            let res = self
                .call(
                    reqwest::Method::PUT,
                    "now",
                    body,
                    Some((&saved.share_id, &secret)),
                )
                .await;
            match res {
                Ok(_) => {
                    tries = 0;
                    delivered = true;
                }
                Err(ShareError::TooSoon) if tries < 3 => {
                    // sent again too quickly (start, then stop at once): wait, then send the newest
                    tries += 1;
                    {
                        let mut i = self.inner.lock().unwrap();
                        if i.now_latest.is_none() {
                            i.now_latest = Some(status);
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(3300)).await;
                }
                Err(_) => {
                    tries = 0;
                    delivered = false;
                }
            }
        }
        delivered
    }

    // One delayed retry at a time
    pub fn claim_pending(&self) -> bool {
        let mut i = self.inner.lock().unwrap();
        if i.pending {
            false
        } else {
            i.pending = true;
            true
        }
    }
    pub fn release_pending(&self) {
        self.inner.lock().unwrap().pending = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    #[test]
    fn plain_http_is_only_for_this_computer() {
        assert!(allowed_api("https://example.com/"));
        assert!(allowed_api("http://127.0.0.1:8080/"));
        assert!(allowed_api("http://127.0.0.1"));
        assert!(!allowed_api("http://127.0.0.1.evil.com/"));
        assert!(!allowed_api("http://example.com/"));
        assert!(!allowed_api(""));
    }

    #[test]
    fn a_saved_link_is_only_ever_a_report_page() {
        assert!(allowed_link(
            "https://d1d0bflw5rdpts.cloudfront.net/r/2aWLxrcDBtZH",
            "2aWLxrcDBtZH"
        ));
        assert!(allowed_link("http://127.0.0.1:8787/r/abc123", "abc123"));
        assert!(!allowed_link(
            "file:///C:/Windows/System32/calc.exe",
            "calc"
        ));
        assert!(!allowed_link("ms-msdt:/id x /r/abc123", "abc123"));
        assert!(!allowed_link("http://example.com/r/abc123", "abc123"));
        assert!(!allowed_link("https://example.com/r/other", "abc123"));
        assert!(!allowed_link("https://example.com/r/abc 123", "abc 123"));
        assert!(!allowed_link("https://example.com/r/", ""));
    }

    #[test]
    fn only_https_or_local_servers() {
        std::env::set_var("KAIZENOTCH_API", "http://example.com");
        assert_eq!(api_url(), None);
        std::env::set_var("KAIZENOTCH_API", "http://127.0.0.1:8787/");
        assert_eq!(api_url().as_deref(), Some("http://127.0.0.1:8787"));
        std::env::remove_var("KAIZENOTCH_API");
        assert!(api_url().unwrap().starts_with("https://"));
    }

    #[test]
    fn starts_off_without_a_saved_link() {
        let dir = tempfile::tempdir().unwrap();
        let share = Share::new("https://example.invalid".into(), dir.path().to_path_buf());
        assert_eq!(share.view(), View::Off);
        assert!(!share.is_on());
    }

    // ---- Stop, when the service, the internet or the credential store does not help. Against a made-up
    // service on this computer, with the key in memory. ----

    struct Memory(Mutex<Key>);
    impl Keys for Arc<Memory> {
        fn save(&self, _: &str, secret: &str) -> bool {
            *self.0.lock().unwrap() = Key::Found(secret.into());
            true
        }
        fn read(&self, _: &str) -> Key {
            self.0.lock().unwrap().clone()
        }
        fn delete(&self, _: &str) {
            *self.0.lock().unwrap() = Key::Missing;
        }
    }

    #[derive(Clone)]
    struct Service {
        address: String,
        answer: Arc<Mutex<(u16, &'static str)>>,
        upload_answer: Arc<Mutex<Option<u16>>>, // an answer of its own for uploads
        upload_takes: Arc<Mutex<Duration>>,
        seen: Arc<Mutex<Vec<String>>>,
    }
    impl Service {
        fn new() -> Service {
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let f = Service {
                address: format!("http://{}", server.local_addr().unwrap()),
                answer: Arc::new(Mutex::new((200, "{}"))),
                upload_takes: Arc::default(),
                upload_answer: Arc::default(),
                seen: Arc::default(),
            };
            let me = f.clone();
            std::thread::spawn(move || {
                for s in server.incoming().flatten() {
                    let me = me.clone();
                    std::thread::spawn(move || me.reply(s));
                }
            });
            f
        }
        fn reply(&self, s: std::net::TcpStream) {
            let mut r = BufReader::new(s);
            let (mut first, mut length) = (String::new(), 0);
            r.read_line(&mut first).unwrap();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) < 3 {
                    break;
                }
                if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            r.read_exact(&mut vec![0; length]).unwrap();
            let call = first.rsplit_once(' ').unwrap().0.to_string();
            self.seen.lock().unwrap().push(call.clone());
            if call == "PUT /report" {
                let takes = *self.upload_takes.lock().unwrap();
                std::thread::sleep(takes);
            }
            let (mut code, mut text) = *self.answer.lock().unwrap();
            if call == "PUT /report" {
                code = self.upload_answer.lock().unwrap().unwrap_or(code);
            } else if call == "POST /register" {
                text = r#"{"shareId":"new456","secret":"s2","url":"https://x.test/r/new456"}"#;
            }
            let _ = write!(r.into_inner(), "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
        }
        fn answers(&self, code: u16, text: &'static str) {
            *self.answer.lock().unwrap() = (code, text);
        }
        fn seen(&self) -> Vec<String> {
            self.seen.lock().unwrap().clone()
        }
    }

    struct Case {
        dir: tempfile::TempDir,
        service: Service,
        key: Arc<Memory>,
    }
    impl Case {
        // a computer that is sharing already
        fn new() -> Case {
            let c = Case {
                dir: tempfile::tempdir().unwrap(),
                service: Service::new(),
                key: Arc::new(Memory(Mutex::new(Key::Found("s1".into())))),
            };
            let file = r#"{"shareId":"abc123","url":"https://x.test/r/abc123","lastUpload":null,"lastHash":null}"#;
            std::fs::write(c.dir.path().join(FILE), file).unwrap();
            c
        }
        fn share(&self) -> Share {
            Share::with_keys(
                self.service.address.clone(),
                self.dir.path().to_path_buf(),
                Box::new(self.key.clone()),
            )
        }
        fn has(&self, file: &str) -> bool {
            self.dir.path().join(file).exists()
        }
        fn key(&self) -> Key {
            self.key.0.lock().unwrap().clone()
        }
    }
    fn wait<T>(f: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(f)
    }
    fn found() -> Key {
        Key::Found("s1".into())
    }
    fn stopping() -> View {
        View::Stopping {
            url: "https://x.test/r/abc123".into(),
        }
    }

    #[test]
    fn stop_forgets_the_key_once_the_service_confirms() {
        let c = Case::new();
        let s = c.share();
        assert!(s.is_on());
        wait(s.stop());
        assert_eq!((s.view(), s.last_error()), (View::Off, None));
        assert_eq!(c.key(), Key::Missing);
        assert!(!c.has(FILE) && !c.has(STOPPING_FILE));
        assert!(!s.claim_retry());
    }

    #[test]
    fn a_stop_that_did_not_arrive_keeps_the_key_and_is_finished_later() {
        let c = Case::new();
        c.service.answers(500, "{}");
        let s = c.share();
        wait(s.stop());
        assert_eq!((s.view(), s.is_on(), c.key()), (stopping(), false, found()));
        assert!(s.last_error().unwrap().contains("still online"));
        // an older version of the app must find nothing to go on with
        assert!(!c.has(FILE) && c.has(STOPPING_FILE));
        // one loop tries again, waiting longer each time, five minutes at most
        assert!(s.claim_retry() && !s.claim_retry());
        let mut waits = vec![s.next_try().unwrap().as_secs()];
        for _ in 0..5 {
            wait(s.finish_stopping());
            waits.push(s.next_try().unwrap().as_secs());
        }
        assert_eq!(waits, [30, 60, 120, 240, 300, 300]);
        // the app is closed and opened again, and the service is back
        c.service.answers(200, "{}");
        let again = c.share();
        assert!(again.is_stopping() && again.view() == stopping());
        wait(again.finish_stopping());
        assert_eq!((again.view(), again.last_error()), (View::Off, None));
        assert!(c.key() == Key::Missing && !c.has(STOPPING_FILE));
        assert_eq!(again.next_try(), None);
    }

    #[test]
    fn no_internet_is_not_the_end_of_it_either() {
        let c = Case::new();
        let s = Share::with_keys(
            "http://127.0.0.1:1".into(), // nobody answers there
            c.dir.path().to_path_buf(),
            Box::new(c.key.clone()),
        );
        wait(s.stop());
        assert_eq!((s.view(), c.key()), (stopping(), found()));
    }

    #[test]
    fn nothing_is_sent_and_no_new_link_is_made_while_stopping() {
        let c = Case::new();
        c.service.answers(500, "{}");
        let s = c.share();
        wait(s.stop());
        c.service.seen.lock().unwrap().clear();
        wait(async {
            s.upload(true).await;
            s.now(serde_json::json!({"state": "running"})).await;
            s.set_live(false).await;
            s.set_sessions(false);
            s.start().await;
        });
        assert!(c.service.seen().is_empty());
        assert_eq!((s.view(), c.key()), (stopping(), found()));
        assert!(!c.has(FILE) && c.has(STOPPING_FILE));
    }

    #[test]
    fn an_upload_that_ends_after_stop_does_not_turn_sharing_on_again() {
        // the upload itself goes well, finds the link stopped, or fails; Stop arrives or does not
        for (upload_answer, stop_answer) in [(200, 200), (200, 500), (404, 500), (500, 500)] {
            let c = Case::new();
            *c.service.upload_takes.lock().unwrap() = Duration::from_millis(300);
            *c.service.upload_answer.lock().unwrap() = Some(upload_answer);
            c.service.answers(stop_answer, "{}");
            let s = Arc::new(c.share());
            let upload = std::thread::spawn({
                let s = s.clone();
                move || wait(s.upload(true))
            });
            while c.service.seen().is_empty() {
                std::thread::sleep(Duration::from_millis(5));
            }
            wait(s.stop());
            upload.join().unwrap();
            let case = format!("upload {upload_answer}, stop {stop_answer}");
            assert!(!s.is_on() && !c.has(FILE), "{case}");
            assert_eq!(s.is_stopping(), stop_answer != 200, "{case}");
            if stop_answer != 200 {
                assert_eq!(c.key(), found(), "{case}");
                assert!(s.last_error().unwrap().contains("still online"), "{case}");
            }
        }
    }

    #[test]
    fn an_old_stop_without_its_key_never_touches_a_new_link() {
        let c = Case::new();
        c.service.answers(500, "{}");
        wait(c.share().stop());
        *c.key.0.lock().unwrap() = Key::Missing;
        c.service.answers(200, "{}");
        let s = c.share();
        assert_eq!(s.view(), View::Off);
        assert!(s.last_error().unwrap().contains("not on this computer"));
        wait(s.start());
        assert!(s.is_on() && c.has(FILE) && !c.has(STOPPING_FILE));
        // the next launch: the new link, with its own key
        let again = c.share();
        assert!(again.is_on());
        assert_eq!(again.link().as_deref(), Some("https://x.test/r/new456"));
        assert_eq!(c.key(), Key::Found("s2".into()));
    }

    #[test]
    fn a_stop_that_cannot_be_saved_says_to_keep_the_app_open() {
        let c = Case::new();
        c.service.answers(500, "{}");
        let s = c.share();
        // a folder in the file's place: it cannot be written
        std::fs::create_dir_all(c.dir.path().join(STOPPING_FILE).join("x")).unwrap();
        wait(s.stop());
        assert_eq!(s.view(), stopping());
        assert!(s.last_error().unwrap().contains("Keep KaizeNotch open"));
    }

    #[test]
    fn only_the_services_own_no_gives_up_the_key() {
        let c = Case::new();
        c.service.answers(403, r#"{"Message":"Forbidden"}"#); // AWS, not our service
        let s = c.share();
        wait(s.upload(true));
        assert!(s.is_on() && c.key() == found());
        wait(s.stop());
        assert_eq!((s.view(), c.key()), (stopping(), found()));
        c.service.answers(403, r#"{"error":"wrong key"}"#);
        wait(s.stop());
        assert_eq!(s.view(), View::Off);
        assert!(s.last_error().unwrap().contains("90 days"));
        // a link that is gone already is simply done
        let c = Case::new();
        c.service.answers(404, "{}");
        let s = c.share();
        wait(s.stop());
        assert_eq!((s.view(), s.last_error()), (View::Off, None));
    }

    #[test]
    fn a_key_that_cannot_be_read_is_not_shown_as_off() {
        let c = Case::new();
        *c.key.0.lock().unwrap() = Key::Refused;
        let s = c.share();
        assert!(s.is_on() && s.last_error().is_some());
        wait(s.stop());
        assert_eq!(s.view(), stopping());
        assert!(c.service.seen().is_empty());
        *c.key.0.lock().unwrap() = found();
        wait(s.stop());
        assert_eq!(s.view(), View::Off);
        assert_eq!(c.service.seen(), ["POST /stop"]);
        // no key at all: the files came from another computer and are left alone
        let c = Case::new();
        *c.key.0.lock().unwrap() = Key::Missing;
        let s = c.share();
        wait(s.stop());
        assert!(s.view() == View::Off && c.has(FILE) && c.service.seen().is_empty());
    }

    // Talks to the real share service and the system credential store, so it only runs when asked:
    //   cargo test -- --ignored live_share_round_trip
    #[test]
    #[ignore]
    fn live_share_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let api = DEFAULT_API.trim_end_matches('/').to_string();
        let share = Share::new(api, dir.path().to_path_buf());
        tauri::async_runtime::block_on(async {
            share.start().await;
            assert_eq!(share.last_error(), None);
            let View::On { url, last_upload } = share.view() else {
                panic!("sharing did not turn on")
            };
            assert!(last_upload.is_some(), "the first copy was not uploaded");
            let id = url.rsplit('/').next().unwrap().to_string();
            let data_url = url.replace(&format!("/r/{id}"), &format!("/data/{id}.json"));
            let body: serde_json::Value =
                reqwest::get(&data_url).await.unwrap().json().await.unwrap();
            assert_eq!(body["shared"], true);
            assert_eq!(body["sessions"].as_array().unwrap().len(), 0);
            // unchanged report: nothing to upload, no wait asked for
            assert_eq!(share.upload(false).await, None);
            // a second Share on the same folder finds the saved link and the secret
            assert!(Share::new(
                DEFAULT_API.trim_end_matches('/').into(),
                dir.path().to_path_buf()
            )
            .is_on());
            // "doing now": the status is online within a moment, and a second one right after it
            // (sent too soon) still arrives, because the newest status is sent again
            let now_url = data_url.replace(".json", ".now.json");
            share
                .now(serde_json::json!({"state": "running", "name": "Recite Quran", "remaining": 900, "planned": 15}))
                .await;
            let now: serde_json::Value = reqwest::get(format!("{now_url}?a=1"))
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(now["state"], "running");
            assert_eq!(now["name"], "Recite Quran");
            share.now(serde_json::json!({"state": "idle"})).await;
            let now: serde_json::Value = reqwest::get(format!("{now_url}?a=2"))
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(now["state"], "idle");
            share.stop().await;
            assert_eq!(share.view(), View::Off);
            assert!(!dir.path().join("share.json").exists());
            let after = reqwest::get(format!("{data_url}?after=stop"))
                .await
                .unwrap()
                .status()
                .as_u16();
            assert!(
                after == 403 || after == 404,
                "the copy is still online: {after}"
            );
        });
    }
}
