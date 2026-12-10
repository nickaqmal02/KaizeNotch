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
}

pub struct Share {
    api: String,
    folder: PathBuf,
    client: reqwest::Client,
    inner: Mutex<Inner>,
}

struct Inner {
    saved: Option<Saved>,
    working: bool,
    pending: bool,
    pub last_error: Option<String>,
    now_latest: Option<serde_json::Value>, // the newest "doing now" status not sent yet
    now_busy: bool,                        // one sender at a time
}

#[derive(Debug)]
pub enum ShareError {
    BadReply,
    Keychain,
    Gone,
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

fn keyring_entry(account: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, account).ok()
}

impl Share {
    pub fn new(api: String, folder: PathBuf) -> Share {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        let saved: Option<Saved> = std::fs::read_to_string(folder.join("share.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .filter(|s: &Saved| allowed_link(&s.url, &s.share_id))
            .filter(|s: &Saved| {
                keyring_entry(&s.share_id)
                    .and_then(|e| e.get_password().ok())
                    .is_some()
            });
        Share {
            api,
            folder,
            client,
            inner: Mutex::new(Inner {
                saved,
                working: false,
                pending: false,
                last_error: None,
                now_latest: None,
                now_busy: false,
            }),
        }
    }

    pub fn view(&self) -> View {
        let i = self.inner.lock().unwrap();
        if i.working {
            return View::Working;
        }
        match &i.saved {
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
        self.inner.lock().unwrap().saved.is_some()
    }
    pub fn link(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .map(|s| s.url.clone())
    }

    fn secret(&self) -> Option<(Saved, String)> {
        let saved = self.inner.lock().unwrap().saved.clone()?;
        let secret = keyring_entry(&saved.share_id)?.get_password().ok()?;
        Some((saved, secret))
    }

    fn persist(&self, saved: &Saved) {
        if let Ok(text) = serde_json::to_string_pretty(saved) {
            let _ = write_atomic(&self.folder.join("share.json"), text.as_bytes());
        }
    }

    fn forget(&self) {
        let mut i = self.inner.lock().unwrap();
        if let Some(s) = i.saved.take() {
            if let Some(e) = keyring_entry(&s.share_id) {
                let _ = e.delete_credential();
            }
        }
        let _ = std::fs::remove_file(self.folder.join("share.json"));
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
            403 | 404 => Err(ShareError::Gone),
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
            keyring_entry(id)
                .ok_or(ShareError::Keychain)?
                .set_password(secret)
                .map_err(|_| ShareError::Keychain)?;
            let saved = Saved {
                share_id: id.into(),
                url: url.into(),
                last_upload: None,
                last_hash: None,
                live: true,
                sessions: true,
            };
            self.persist(&saved);
            self.inner.lock().unwrap().saved = Some(saved);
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

    // Turn sharing off: the server deletes the copy and revokes the secret; this computer forgets both
    pub async fn stop(&self) {
        let Some((saved, secret)) = self.secret() else {
            self.forget();
            return;
        };
        self.inner.lock().unwrap().working = true;
        let res = self
            .call(
                reqwest::Method::POST,
                "stop",
                b"{}".to_vec(),
                Some((&saved.share_id, &secret)),
            )
            .await;
        let mut err = None;
        if let Err(e) = res {
            if !matches!(e, ShareError::Gone) {
                err = Some("Stopped on this computer. The page goes offline once the server is reachable again.".to_string());
            }
        }
        self.forget();
        let mut i = self.inner.lock().unwrap();
        i.working = false;
        i.last_error = err;
    }

    // Upload when the report changed. Returns how long to wait before trying again, if it is too soon.
    pub async fn upload(&self, force: bool) -> Option<Duration> {
        let (mut saved, secret) = self.secret()?;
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
            Ok(_) => {
                saved.last_upload = Some(Utc::now());
                saved.last_hash = Some(hash);
                self.persist(&saved);
                let mut i = self.inner.lock().unwrap();
                i.saved = Some(saved);
                i.last_error = None;
                None
            }
            Err(ShareError::Gone) => {
                self.forget();
                self.inner.lock().unwrap().last_error = Some(
                    "This link was stopped on the server. Turn sharing on again for a new link."
                        .into(),
                );
                None
            }
            Err(ShareError::TooSoon) => Some(Duration::from_secs(30)),
            Err(e) => {
                self.inner.lock().unwrap().last_error = Some(e.message());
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
        let saved = {
            let mut i = self.inner.lock().unwrap();
            if let Some(s) = i.saved.as_mut() {
                s.sessions = on;
            }
            i.saved.clone()
        };
        if let Some(s) = saved {
            self.persist(&s);
        }
    }

    // Turning it off also clears what the page shows
    pub async fn set_live(&self, on: bool) {
        if !on {
            let _ = self.send_now(serde_json::json!({"state": "idle"})).await;
        }
        let saved = {
            let mut i = self.inner.lock().unwrap();
            if let Some(s) = i.saved.as_mut() {
                s.live = on;
            }
            i.saved.clone()
        };
        if let Some(s) = saved {
            self.persist(&s);
        }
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
