// Sessions on all of a person's devices. Off until they switch it on, on each device.
// This file is the same in KaizeNotch for Windows and for Android; the Mac app does the same thing in
// SessionSync.swift.
//
// A finished session never changes and has an id of its own, so there is nothing to merge: a device adds
// the ones it does not have (store::add_rows) and sends the ones the service does not have. Nothing is
// ever changed or removed here, and the same session cannot be counted twice.
//
// sync.json: on or off, whose sessions these are, how far this device has read, and the ids that are
// known to be at the service.

use crate::account::Account;
use crate::store::{write_atomic, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const ROWS_AT_ONCE: usize = 100; // the most the service takes in one request
const EVERY: Duration = Duration::from_secs(300); // look for other devices' sessions this often
const AFTER_A_PROBLEM: Duration = Duration::from_secs(60);
// Two devices can be sending at the same moment, and the later one can be written first: each look goes
// back two minutes (the service counts in millionths of a second)
const OVERLAP: i64 = 120_000_000;
// Once a day everything is compared from the beginning. It costs little, and puts right what this device
// cannot know: the copy online was deleted from another one, or an older session file was put back here.
const COMPARE_ALL: i64 = 24 * 3600 * 1000;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    on: bool,
    #[serde(default)]
    login: String, // the log in it was switched on for
    #[serde(default)]
    account: String, // the service's mark for whose sessions these are; "" = not asked yet
    #[serde(default)]
    cursor: i64,
    #[serde(default)]
    known: BTreeSet<String>,
    #[serde(default)]
    refused: usize, // how many sessions the service would not take
    #[serde(default)]
    compared: i64, // when everything was last compared from the beginning (the same clock as `last`)
    #[serde(default)]
    last: i64, // when it last worked (this device's clock, milliseconds)
}

struct Tried {
    at: Instant,
    size: u64, // of the session file then: another size means a new session
    problem: Option<String>,
}

pub struct Sync {
    path: PathBuf,
    saved: Mutex<Saved>,
    tried: Mutex<Option<Tried>>,
    running: AtomicBool,
}

// Clears `running` however the work ends
struct Running<'a>(&'a AtomicBool);
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn size(store: &Store) -> u64 {
    std::fs::metadata(store.sessions_path()).map_or(0, |m| m.len())
}

impl Sync {
    pub fn new(folder: &std::path::Path) -> Sync {
        let path = folder.join("sync.json");
        let saved = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Sync {
            path,
            saved: Mutex::new(saved),
            tried: Mutex::new(None),
            running: AtomicBool::new(false),
        }
    }

    fn saved(&self) -> MutexGuard<'_, Saved> {
        self.saved.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tried(&self) -> MutexGuard<'_, Option<Tried>> {
        self.tried.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, how: impl FnOnce(&mut Saved)) {
        let mut s = self.saved();
        how(&mut s);
        if let Ok(text) = serde_json::to_string(&*s) {
            let _ = write_atomic(&self.path, text.as_bytes());
        }
    }

    pub fn is_on(&self) -> bool {
        self.saved().on
    }

    // For the page
    pub fn view(&self) -> Value {
        let s = self.saved();
        let problem = self.tried().as_ref().and_then(|t| t.problem.clone());
        json!({"on": s.on, "last": s.last, "refused": s.refused, "problem": problem, "busy": self.running.load(Ordering::SeqCst)})
    }

    // From the start: what this device knew may be from another time or another account
    pub async fn switch_on(&self, account: &Account) {
        self.finished().await; // (switched off a moment ago)
        *self.tried() = None;
        self.change(|s| {
            *s = Saved {
                on: true,
                login: account.login().unwrap_or_default(),
                ..Saved::default()
            }
        });
    }

    // This device stops; its sessions stay on it. forget: the copy at the service is deleted too, and an
    // error (off all the same) says when that could not be done.
    pub async fn switch_off(&self, account: &Account, forget: bool) -> Result<(), String> {
        self.change(|s| s.on = false);
        *self.tried() = None;
        if !forget {
            return Ok(());
        }
        self.finished().await;
        account
            .sessions(reqwest::Method::DELETE, "sessions", None)
            .await
            .map(|_| ())
            .map_err(|_| "Syncing is off, but the copy online could not be deleted. Switch it on and off again to retry.".into())
    }

    // Before the copy online is deleted: what is being sent right now would come in after that
    pub async fn finished(&self) {
        while self.running.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // The account goes, and its sessions online with it: nothing may be sent after them. If it could not
    // be deleted, syncing goes on (from the start: the copy may be gone already).
    pub async fn delete_account(&self, account: &Account) -> Result<(), crate::account::Problem> {
        let was_on = self.is_on();
        self.change(|s| s.on = false);
        *self.tried() = None;
        self.finished().await;
        let result = account.delete_account().await;
        if result.is_err() && was_on && account.view()["signedIn"] == true {
            self.switch_on(account).await;
        }
        result
    }

    // Is there a reason to go now: a new session here, or time to look for the others'?
    pub fn is_due(&self, store: &Store) -> bool {
        self.is_on()
            && !self.running.load(Ordering::SeqCst)
            && self.tried().as_ref().map_or(true, |t| {
                let wait = if t.problem.is_some() {
                    AFTER_A_PROBLEM
                } else {
                    EVERY
                };
                t.at.elapsed() >= wait || (t.problem.is_none() && t.size != size(store))
            })
    }

    // Off, and the page says why
    fn stop(&self, why: &str) -> String {
        self.change(|s| *s = Saved::default());
        *self.tried() = Some(Tried {
            at: Instant::now(),
            size: 0,
            problem: Some(why.into()),
        });
        why.into()
    }

    // Fetches and sends. How many sessions of other devices were added here.
    // `store` is asked for each time and let go before anything is sent: it may be a lock. Whoever holds it
    // may ask view() and is_due(), so it is never asked for while `saved` or `tried` is held here.
    pub async fn run<G: Deref<Target = Store>>(
        &self,
        account: &Account,
        store: impl Fn() -> G,
    ) -> Result<usize, String> {
        if !self.is_on() || self.running.swap(true, Ordering::SeqCst) {
            return Ok(0);
        }
        let _running = Running(&self.running);
        let Some(login) = account.login() else {
            return Ok(0);
        };
        if login != self.saved().login {
            return Err(self.stop("You logged in again, so syncing was switched off. Switch it on to sync all sessions on this device with this account."));
        }
        let mut seen = size(&store());
        let result = self.exchange(account, &store, &mut seen).await;
        if self.is_on() {
            if result.is_ok() {
                self.change(|s| s.last = chrono::Utc::now().timestamp_millis());
            }
            *self.tried() = Some(Tried {
                at: Instant::now(),
                size: seen,
                problem: result.as_ref().err().cloned(),
            });
        }
        result
    }

    async fn exchange<G: Deref<Target = Store>>(
        &self,
        account: &Account,
        store: &impl Fn() -> G,
        seen: &mut u64, // the session file's size when it was read for sending
    ) -> Result<usize, String> {
        let odd = || "The sync service had a problem. Try again in a moment.".to_string();
        let mut added = 0;
        let now = chrono::Utc::now().timestamp_millis();
        if (now - self.saved().compared).abs() >= COMPARE_ALL {
            self.change(|s| {
                s.cursor = 0;
                s.known.clear();
                s.refused = 0;
                s.compared = 0; // (until it is done)
            });
        }
        let mut since = (self.saved().cursor - OVERLAP).max(0);
        loop {
            let said = account
                .sessions(
                    reqwest::Method::GET,
                    &format!("sessions?since={since}"),
                    None,
                )
                .await
                .map_err(|p| p.text)?;
            let (Some(whose), Some(rows), Some(cursor)) = (
                said["account"].as_str(),
                said["rows"].as_array(),
                said["cursor"].as_i64(),
            ) else {
                return Err(odd());
            };
            let before = self.saved().clone();
            if !before.on {
                return Ok(added);
            }
            if !before.account.is_empty() && before.account != whose {
                return Err(self.stop("Another account is logged in here now, so syncing was switched off. Switch it on to sync all sessions on this device with this account."));
            }
            let new: Vec<Value> = rows
                .iter()
                .filter(|r| {
                    r["id"]
                        .as_str()
                        .is_some_and(|id| !before.known.contains(id))
                })
                .cloned()
                .collect();
            added += store()
                .add_rows(&new)
                .map_err(|e| format!("Could not save the sessions: {e}"))?;
            self.change(|s| {
                s.account = whose.into();
                s.cursor = s.cursor.max(cursor);
                s.known
                    .extend(rows.iter().filter_map(|r| r["id"].as_str()).map(Into::into));
            });
            if said["more"] != true {
                break;
            }
            if cursor <= since {
                return Err(odd()); // it would go on for ever
            }
            since = cursor;
        }
        self.change(|s| {
            if s.compared == 0 {
                s.compared = now;
            }
        });
        // (one that is finished from here on makes the file longer, and goes next time)
        let rows = {
            let store = store();
            *seen = size(&store);
            store.rows_to_send()
        }
        .map_err(|e| format!("Could not read the sessions: {e}"))?;
        let known = self.saved().known.clone();
        let rows: Vec<Value> = rows
            .into_iter()
            .filter(|r| r["id"].as_str().is_some_and(|id| !known.contains(id)))
            .collect();
        for rows in rows.chunks(ROWS_AT_ONCE) {
            if !self.is_on() {
                break;
            }
            // (someone else may have logged in since the last hundred)
            if account.login().as_ref() != Some(&self.saved().login) {
                return Err("You logged out while syncing.".into());
            }
            let said = account
                .sessions(
                    reqwest::Method::PUT,
                    "sessions",
                    Some(json!({ "rows": rows })),
                )
                .await
                .map_err(|p| p.text)?;
            // (one the service refused is not sent again before tomorrow either: it never changes)
            self.change(|s| {
                s.refused += said["refused"].as_array().map_or(0, Vec::len);
                s.known
                    .extend(rows.iter().filter_map(|r| r["id"].as_str()).map(Into::into))
            });
        }
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::testing::{logged_in, wait, Asked, Script};

    fn row(n: u32, subject: &str) -> Value {
        json!({"id": format!("{n:08X}-0000-4000-8000-000000000000"), "subject": subject, "detail": "", "category": "academic",
               "planned": 25.0, "actual": 12.3, "started": "2026-12-29T09:00:00+08:00", "ended": "2026-12-29T09:12:18+08:00", "done": false})
    }
    fn answer(rows: &[Value], cursor: i64, more: bool) -> Value {
        json!({"account": "me", "rows": rows, "cursor": cursor, "more": more})
    }
    fn phone(script: Script) -> (tempfile::TempDir, Account, Asked, Sync) {
        let (dir, account, asked) = logged_in(script);
        let sync = Sync::new(dir.path());
        (dir, account, asked, sync)
    }
    fn names(store: &Store) -> Vec<String> {
        store
            .read_rows()
            .iter()
            .map(|r| r["subject"].clone())
            .collect()
    }

    #[test]
    fn each_side_gets_what_it_does_not_have() {
        let (dir, a, asked, sync) = phone(vec![
            (
                "GET sessions?since=0",
                200,
                answer(&[row(1, "From, the \"Mac\"")], 500_000_000, true),
            ),
            (
                "GET sessions?since=500000000",
                200,
                answer(&[row(2, "Mine")], 600_000_000, false),
            ),
            ("PUT sessions", 200, json!({"refused": ["one"]})),
            (
                "GET sessions?since=480000000",
                200,
                answer(
                    &[row(1, "From, the \"Mac\""), row(3, "Later")],
                    700_000_000,
                    false,
                ),
            ),
        ]);
        let store = Store::new(dir.path());
        store
            .add_rows(&[row(2, "Mine"), row(4, "Only here")])
            .unwrap();
        wait(sync.switch_on(&a));
        assert!(sync.is_due(&store));
        assert_eq!(
            wait(sync.run(&a, || Box::new(Store::new(dir.path())))),
            Ok(1)
        );
        assert_eq!(names(&store), ["Mine", "Only here", "From, the \"Mac\""]);
        let sent = asked.lock().unwrap().last().unwrap().1["rows"].clone();
        assert_eq!(sent, json!([row(4, "Only here")])); // the other two are there already
        assert!(!sync.is_due(&store)); // done, for five minutes
                                       // again: the overlap brings one it has, and nothing is sent
        assert_eq!(
            wait(sync.run(&a, || Box::new(Store::new(dir.path())))),
            Ok(1)
        );
        assert_eq!(names(&store).len(), 4);
        // a new session is a reason to go at once
        store.add_rows(&[row(5, "New")]).unwrap();
        assert!(sync.is_due(&store));
        // and the program can be closed in between
        let again = Sync::new(dir.path());
        assert!(again.is_on() && again.saved().known.len() == 4);
    }

    #[test]
    fn a_copy_deleted_from_another_device_is_made_again() {
        let (dir, a, asked, sync) = phone(vec![
            (
                "GET sessions?since=0",
                200,
                answer(&[row(1, "Study")], 500_000_000, false),
            ),
            ("GET sessions?since=0", 200, answer(&[], 0, false)),
            ("PUT sessions", 200, json!({"refused": []})),
        ]);
        wait(sync.switch_on(&a));
        wait(sync.run(&a, || Box::new(Store::new(dir.path())))).unwrap();
        sync.change(|s| s.compared -= COMPARE_ALL); // a day later
        wait(sync.run(&a, || Box::new(Store::new(dir.path())))).unwrap();
        assert_eq!(
            asked.lock().unwrap().last().unwrap().1["rows"],
            json!([row(1, "Study")])
        );
    }

    #[test]
    fn off_means_nothing_is_asked_or_sent() {
        let (dir, a, asked, sync) = phone(vec![]);
        let store = Store::new(dir.path());
        store.add_rows(&[row(1, "Private")]).unwrap();
        assert!(!sync.is_due(&store));
        assert_eq!(
            wait(sync.run(&a, || Box::new(Store::new(dir.path())))),
            Ok(0)
        );
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn someone_elses_sessions_are_never_mixed_in() {
        let mut theirs = answer(&[row(9, "Theirs")], 1, false);
        theirs["account"] = json!("someone else");
        let (dir, a, asked, sync) = phone(vec![
            ("GET sessions?since=0", 200, answer(&[], 0, false)),
            ("GET sessions?since=0", 200, theirs),
        ]);
        let store = Store::new(dir.path());
        wait(sync.switch_on(&a));
        wait(sync.run(&a, || Box::new(Store::new(dir.path())))).unwrap();
        store.add_rows(&[row(1, "Mine")]).unwrap();
        assert!(wait(sync.run(&a, || Box::new(Store::new(dir.path())))).is_err());
        assert_eq!(names(&store), ["Mine"]);
        assert!(!sync.is_on());
        assert!(sync.view()["problem"]
            .as_str()
            .unwrap()
            .contains("Another account"));
        assert!(asked
            .lock()
            .unwrap()
            .iter()
            .all(|(what, _)| !what.starts_with("PUT")));
    }

    #[test]
    fn a_problem_is_told_and_tried_again_later() {
        let (dir, a, _, sync) = phone(vec![("GET sessions?since=0", 500, json!({}))]);
        let store = Store::new(dir.path());
        wait(sync.switch_on(&a));
        assert!(wait(sync.run(&a, || Box::new(Store::new(dir.path())))).is_err());
        assert!(sync.view()["problem"].is_string() && sync.is_on());
        store.add_rows(&[row(1, "Study")]).unwrap();
        assert!(!sync.is_due(&store)); // not at once: a minute later
    }

    #[test]
    fn switching_off_can_delete_the_copy_online() {
        let (dir, a, asked, sync) = phone(vec![("DELETE sessions", 200, json!({"ok": true}))]);
        let store = Store::new(dir.path());
        store.add_rows(&[row(1, "Study")]).unwrap();
        wait(sync.switch_on(&a));
        wait(sync.switch_off(&a, false)).unwrap();
        assert!(asked.lock().unwrap().is_empty());
        wait(sync.switch_off(&a, true)).unwrap();
        assert_eq!(asked.lock().unwrap().last().unwrap().0, "DELETE sessions");
        assert_eq!(names(&store), ["Study"]); // the ones here stay
    }

    #[test]
    fn another_log_in_does_not_go_on_with_it() {
        let (dir, a, asked, sync) = phone(vec![]);
        Store::new(dir.path()).add_rows(&[row(1, "Mine")]).unwrap();
        // switched on without internet, so it was never learned whose sessions these are
        sync.change(|s| {
            s.on = true;
            s.login = "an earlier one".into();
        });
        assert!(wait(sync.run(&a, || Box::new(Store::new(dir.path())))).is_err());
        assert!(!sync.is_on() && sync.view()["problem"].is_string());
        assert!(asked.lock().unwrap().is_empty());
    }

    // The phone holds the store's lock while it asks view() and is_due(): neither may wait for the other
    #[test]
    fn a_locked_store_never_hangs() {
        const RUNS: i64 = 40;
        let mut script = vec![("GET sessions?since=0", 200, answer(&[], 0, false))];
        script.push(("PUT sessions", 200, json!({"refused": []})));
        for _ in 1..RUNS {
            script.push(("GET sessions?since=0", 200, answer(&[], 0, false)));
        }
        let (dir, a, _, sync) = phone(script);
        let store = Mutex::new(Store::new(dir.path()));
        let rows: Vec<Value> = (0..90).map(|n| row(n, "Study")).collect();
        store.lock().unwrap().add_rows(&rows).unwrap();
        wait(sync.switch_on(&a));
        let (done, sync, a) = (
            AtomicBool::new(false),
            std::sync::Arc::new(sync),
            std::sync::Arc::new(a),
        );
        let store = std::sync::Arc::new(store);
        let (tell, told) = std::sync::mpsc::channel();
        let (sync2, store2) = (sync.clone(), store.clone());
        std::thread::spawn(move || {
            for _ in 0..RUNS {
                wait(sync2.run(&a, || store2.lock().unwrap())).unwrap();
            }
            tell.send(()).unwrap();
        });
        let start = Instant::now();
        while !done.load(Ordering::SeqCst) {
            // (a hang here would stop the test too, so the lock is only tried)
            if let Ok(s) = store.try_lock() {
                let held = Instant::now();
                while sync.saved.try_lock().is_err() {
                    assert!(held.elapsed() < Duration::from_secs(5), "a deadlock");
                }
                sync.is_due(&s);
            }
            if told.try_recv().is_ok() {
                done.store(true, Ordering::SeqCst);
            }
            assert!(start.elapsed() < Duration::from_secs(30), "it hangs");
        }
    }
}
