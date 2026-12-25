// The rules for the optional AI quota (the same cases as the Mac's NineRouterTests), and the manager
// against a small made-up 9router on this computer. No real password store is touched here.

use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn claude() -> Value {
    json!({"plan": "Claude Code", "quotas": {
        "session (5h)": {"used": 18, "total": 100, "remaining": 82, "remainingPercentage": 82, "resetAt": "2026-12-20T05:00:00.000Z", "unlimited": false},
        "weekly (7d)": {"used": 61.5, "total": 100, "remaining": 38.5, "remainingPercentage": 38.5, "resetAt": "2026-12-23T00:00:00Z"},
        "weekly opus (7d)": {"used": 90, "total": 100, "remaining": 10, "remainingPercentage": 10, "resetAt": "2026-12-23T00:00:00Z"}}})
}

fn codex() -> Value {
    json!({"plan": "plus", "quotas": {
        "weekly": {"used": 30, "total": 100, "remaining": 70, "resetAt": "2026-12-25T10:00:00Z"},
        "session": {"used": 95, "total": 100, "remaining": 5, "resetAt": 1797750000}}})
}

fn deepseek() -> Value {
    json!({"plan": "DeepSeek", "quotas": {"Balance (USD)": {"remainingPercentage": 100, "used": 0, "total": 13.16, "unlimited": false, "resetAt": null}}})
}

fn three() -> Vec<Quota> {
    vec![
        quota(&claude(), "a1", "claude", "Claude").unwrap(),
        quota(&codex(), "b2", "codex", "Codex").unwrap(),
        quota(&deepseek(), "d1", "deepseek", "DeepSeek").unwrap(),
    ]
}

#[test]
fn only_this_computer_may_use_plain_http() {
    let a = |t: &str| address(t).map(|u| address_text(&u));
    let ok = |t: &str, want: &str| assert_eq!(a(t).as_deref(), Some(want), "{t}");
    ok("127.0.0.1:20128", "http://127.0.0.1:20128");
    ok(
        "  http://localhost:20128/dashboard?x=1 ",
        "http://localhost:20128",
    );
    ok("http://[::1]:20128", "http://[::1]:20128");
    ok("https://ai.example.com/", "https://ai.example.com");
    ok("HTTPS://AI.Example.com:8443", "https://ai.example.com:8443");
    ok("https://user:pw@ai.example.com", "https://ai.example.com");
    // another computer over plain http: the password would cross the network readable
    for bad in [
        "http://192.0.2.7:20128",
        "192.0.2.7:20128",
        "http://127.0.0.1.example.com",
        "http://127.0.0.1@example.com",
        "ftp://127.0.0.1",
        "file:///etc/passwd",
        "",
    ] {
        assert_eq!(a(bad), None, "{bad}");
    }
}

#[test]
fn the_log_in_cookie_is_found_among_others() {
    let c = |t: &str| auth_cookie(t);
    assert_eq!(
        c("auth_token=eyJ.abc.def; Path=/; HttpOnly").as_deref(),
        Some("auth_token=eyJ.abc.def")
    );
    assert_eq!(
        c("theme=dark; Path=/, auth_token=xyz123; Path=/").as_deref(),
        Some("auth_token=xyz123")
    );
    assert_eq!(c("not_auth_token=nope; Path=/"), None);
    assert_eq!(c("auth_token=; Path=/"), None);
}

#[test]
fn only_active_accounts_are_asked_about() {
    let list = connections(&json!({"connections": [
        {"id": "a1", "provider": "claude", "name": "one", "isActive": true},
        {"id": "b2", "provider": "codex"},
        {"id": "c3", "provider": "kimi", "isActive": false},
        {"provider": "kiro"}, {"id": "", "provider": "x"}]}));
    let ids: Vec<_> = list.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["a1", "b2"]);
    assert!(connections(&json!([])).is_empty());
    assert!(connections(&Value::Null).is_empty());
}

#[test]
fn limits_come_out_in_order_with_their_resets() {
    let q = quota(&claude(), "a1", "claude", "Claude").unwrap();
    let left: Vec<_> = q
        .windows
        .iter()
        .map(|w| (w.label.as_str(), w.left))
        .collect();
    assert_eq!(left, [("5h", 82.0), ("Week", 38.5), ("Opus week", 10.0)]);
    assert_eq!(q.windows[0].reset_at, Some(1_797_742_800_000));
    assert_eq!(q.windows[1].left_text, "38% left");
    // Codex: no percentage given, and the reset in seconds
    let q = quota(&codex(), "b2", "codex", "Codex").unwrap();
    let left: Vec<_> = q
        .windows
        .iter()
        .map(|w| (w.label.as_str(), w.left))
        .collect();
    assert_eq!(left, [("Session", 5.0), ("Week", 70.0)]);
    assert_eq!(q.windows[0].reset_at, Some(1_797_750_000_000));
}

#[test]
fn plain_api_keys_are_left_out_and_problems_are_said() {
    let q = |v: Value| quota(&v, "k", "kimi", "Kimi");
    assert_eq!(
        q(json!({"message": "Usage not available for this connection"})),
        None
    );
    let note = |v: Value| q(v).unwrap().note.unwrap();
    assert_eq!(
        note(json!({"error": "Credential refresh failed"})),
        "Credential refresh failed"
    );
    assert_eq!(
        note(json!({"message": "é".repeat(200)})).chars().count(),
        70
    );
    assert_eq!(note(json!({})), "No limits reported");
    assert_eq!(note(Value::Null), "No limits reported");
}

#[test]
fn the_pill_shows_the_lowest_or_the_picked_account() {
    let all = three();
    let low = |pick| on_pill(&all, pick).unwrap();
    assert_eq!(
        (low(None).label.as_str(), low(None).value.as_str()),
        ("Codex Session", "5%")
    );
    assert_eq!(low(Some("a1")).label, "Claude Opus week");
    assert_eq!(low(Some("d1")).value, "$13.16"); // a prepaid balance is never "running out"
    assert_eq!(low(Some("gone")).label, "Codex Session");
    assert_eq!(on_pill(&[], None), None);
    let free = json!({"quotas": {"weekly": {"remaining": 0, "total": 9, "unlimited": true}}});
    let free = quota(&free, "f", "x", "X").unwrap();
    assert!(tightest([&free]).is_none());
}

#[test]
fn window_names_read_as_short_labels() {
    for (name, want) in [
        ("session (5h)", "5h"),
        ("weekly (7d)", "Week"),
        ("weekly opus (7d)", "Opus week"),
        ("session", "Session"),
        ("review_weekly", "Review week"),
        ("spark_session", "Spark session"),
        ("Balance (USD)", "Balance"),
        ("odd )(", "Odd )("),
        ("", ""),
    ] {
        assert_eq!(window_label(name), want, "{name}");
    }
}

#[test]
fn two_accounts_of_one_provider_are_told_apart() {
    let c = |id: &str, provider: &str, name: &str| Connection {
        id: id.into(),
        provider: provider.into(),
        name: name.into(),
    };
    let l = labels(&[
        c("a", "codex", "home"),
        c("b", "codex", "work"),
        c("c", "claude", "mine"),
        c("d", "gemini-cli", ""),
    ]);
    let l: Vec<_> = l.values().map(String::as_str).collect();
    assert_eq!(l, ["Codex · home", "Codex · work", "Claude", "Gemini"]);
}

#[test]
fn the_live_stream_says_who_is_working() {
    let busy = json!({"activeRequests": [
        {"provider": "Claude", "count": 1}, {"provider": "codex", "count": 0}, {"provider": ""}]});
    assert_eq!(working(&busy), BTreeSet::from(["claude".to_string()]));
    assert!(working(&json!({"activeRequests": []})).is_empty());
    assert!(working(&Value::Null).is_empty());
}

#[test]
fn an_id_cannot_leave_its_part_of_the_address() {
    let base = address("127.0.0.1:1").unwrap();
    let url = usage_url(&base, "../auth/x?y#z", true);
    assert_eq!(
        url.as_str(),
        "http://127.0.0.1:1/api/usage/..%2Fauth%2Fx%3Fy%23z?force=1"
    );
}

// MARK: against a made-up 9router

#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);
impl Secrets for Arc<Memory> {
    fn save(&self, address: &str, password: &str) -> bool {
        let mut m = self.0.lock().unwrap();
        m.insert(address.into(), password.into());
        true
    }
    fn read(&self, address: &str) -> Option<String> {
        self.0.lock().unwrap().get(address).cloned()
    }
    fn delete(&self, address: &str) {
        self.0.lock().unwrap().remove(address);
    }
}

struct Fake {
    address: String,
    password: Arc<Mutex<String>>,
    session: Arc<Mutex<u32>>, // a new number makes every earlier log in invalid
    log_ins: Arc<Mutex<u32>>,
}

// Password "right"; every call but health, the login question and the log in needs its cookie
fn fake() -> Fake {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let f = Fake {
        address: format!("http://{}", server.local_addr().unwrap()),
        password: Arc::new(Mutex::new("right".into())),
        session: Arc::default(),
        log_ins: Arc::default(),
    };
    let (password, session, log_ins) = (f.password.clone(), f.session.clone(), f.log_ins.clone());
    std::thread::spawn(move || {
        for s in server.incoming().flatten() {
            let (password, session, log_ins) = (password.clone(), session.clone(), log_ins.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(s);
                let (mut first, mut length, mut cookie) = (String::new(), 0, String::new());
                r.read_line(&mut first).unwrap();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) < 3 {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    match k.to_lowercase().as_str() {
                        "content-length" => length = v.trim().parse().unwrap(),
                        "cookie" => cookie = v.trim().to_string(),
                        _ => {}
                    }
                }
                let mut body = vec![0; length];
                r.read_exact(&mut body).unwrap();
                let mut s = r.into_inner();
                let good = format!("auth_token=t{}", session.lock().unwrap());
                let url = first.split(' ').nth(1).unwrap_or("").to_string();
                let (code, json, extra) = match url.as_str() {
                    "/api/health" => (200, json!({"ok": true}), String::new()),
                    "/api/settings/require-login" => {
                        (200, json!({"requireLogin": true}), String::new())
                    }
                    "/api/auth/login" => {
                        *log_ins.lock().unwrap() += 1;
                        let sent: Value = serde_json::from_slice(&body).unwrap();
                        if sent["password"] == json!(*password.lock().unwrap()) {
                            let set = format!("Set-Cookie: {good}; Path=/; HttpOnly\r\n");
                            (200, json!({"success": true}), set)
                        } else {
                            (401, json!({"error": "no"}), String::new())
                        }
                    }
                    _ if cookie != good => (401, json!({"error": "no"}), String::new()),
                    "/api/usage/stream" => {
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: ping\n\ndata: {\"activeReq");
                        std::thread::sleep(Duration::from_millis(60)); // one message in two pieces
                        let _ = s.write_all(b"uests\":[{\"provider\":\"codex\",\"count\":1}]}\n\n");
                        std::thread::sleep(Duration::from_secs(20));
                        return;
                    }
                    "/api/providers" => (
                        200,
                        json!({"connections": [{"id": "a1", "provider": "claude"}, {"id": "b2", "provider": "codex"}, {"id": "k", "provider": "openai"}]}),
                        String::new(),
                    ),
                    "/api/usage/a1" | "/api/usage/a1?force=1" => (200, claude(), String::new()),
                    "/api/usage/b2" | "/api/usage/b2?force=1" => (200, codex(), String::new()),
                    "/api/usage/stats?period=today" => {
                        (200, json!({"totalCost": 1.234}), String::new())
                    }
                    "/api/usage/stats?period=7d" => {
                        (200, json!({"totalCost": 45.6}), String::new())
                    }
                    _ => (
                        200,
                        json!({"message": "Usage not available for this connection"}),
                        String::new(),
                    ),
                };
                let text = json.to_string();
                let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{text}", text.len());
            });
        }
    });
    f
}

fn manager(folder: &std::path::Path) -> (Arc<NineRouter>, Arc<Memory>) {
    let secrets = Arc::new(Memory::default());
    let n = NineRouter::new(folder.into(), Box::new(secrets.clone()));
    (Arc::new(n), secrets)
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("never happened: {what}");
}

fn block<T>(f: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(f)
}

#[test]
fn connecting_shows_the_limits_and_the_glow_and_disconnecting_forgets() {
    let (dir, f) = (tempfile::tempdir().unwrap(), fake());
    let (n, secrets) = manager(dir.path());
    assert_eq!(n.view()["connected"], false);
    block(n.connect(&f.address, "right")).unwrap();
    let v = n.view();
    assert_eq!(v["connected"], true);
    assert_eq!(v["quotas"].as_array().unwrap().len(), 2); // the plain API key is left out
    assert_eq!(v["onPill"]["value"], "5%");
    assert_eq!(
        (&v["costToday"], &v["costWeek"]),
        (&json!("$1.23"), &json!("$46"))
    );
    assert_eq!(*f.log_ins.lock().unwrap(), 1);
    // the password is in the credential store and nowhere in the file
    let file = dir.path().join("ninerouter.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(&f.address) && !text.contains("right"));

    wait_for("the glow", || n.view()["glowing"] == "codex");
    // another account picked: only that one's requests glow
    n.set_on_pill("a1");
    assert_eq!(n.view()["glowing"], Value::Null);
    n.set_on_pill("off");
    assert_eq!(n.view()["onPill"], Value::Null);
    n.set_on_pill("lowest");
    assert_eq!(n.view()["glowing"], "codex");
    n.set_glow(false);
    assert_eq!(n.view()["glowing"], Value::Null);
    n.set_glow(true);
    wait_for("the glow again", || n.view()["glowing"] == "codex");

    // the next start reads the same choices
    let again = NineRouter::new(dir.path().into(), Box::new(secrets.clone()));
    assert!(again.connected());
    assert_eq!(again.view()["showOnPill"], true);

    n.disconnect();
    let v = n.view();
    assert_eq!(
        (&v["connected"], &v["glowing"]),
        (&json!(false), &Value::Null)
    );
    assert!(v["quotas"].as_array().unwrap().is_empty());
    assert!(secrets.0.lock().unwrap().is_empty());
    assert!(!std::fs::read_to_string(&file).unwrap().contains("http"));
}

#[test]
fn a_wrong_password_or_address_is_said_and_nothing_is_saved() {
    let (dir, f) = (tempfile::tempdir().unwrap(), fake());
    let (n, secrets) = manager(dir.path());
    let fails = |a: &str, p: &str| block(n.connect(a, p)).unwrap_err();
    assert_eq!(fails(&f.address, "wrong"), WRONG_PASSWORD);
    assert!(fails(&f.address, "").contains("dashboard password"));
    assert!(fails("http://192.0.2.7:20128", "right").contains("https://"));
    assert!(fails("http://127.0.0.1:1", "right").contains("Is it running?"));
    assert!(!n.connected() && secrets.0.lock().unwrap().is_empty());
    assert!(!dir.path().join("ninerouter.json").exists());
}

#[test]
fn a_log_in_that_ran_out_is_renewed_and_a_changed_password_is_not_hammered() {
    let (dir, f) = (tempfile::tempdir().unwrap(), fake());
    let (n, _) = manager(dir.path());
    block(n.connect(&f.address, "right")).unwrap();
    n.set_glow(false); // only the refreshes are counted here
    *f.session.lock().unwrap() += 1;
    block(n.refresh(true));
    assert_eq!(n.view()["problem"], Value::Null);
    assert_eq!(*f.log_ins.lock().unwrap(), 2);

    *f.session.lock().unwrap() += 1;
    *f.password.lock().unwrap() = "changed".into();
    block(n.refresh(true));
    let v = n.view();
    assert_eq!(v["problem"], OLD_PASSWORD);
    assert_eq!(v["quotas"].as_array().unwrap().len(), 2); // the last numbers stay
    assert_eq!(*f.log_ins.lock().unwrap(), 3);
    assert!(!n.due());
    block(n.refresh_if_old());
    assert_eq!(*f.log_ins.lock().unwrap(), 3);
}

#[test]
fn a_changed_file_cannot_send_the_password_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ninerouter.json");
    std::fs::write(&file, r#"{"address":"http://192.0.2.7","asked":true}"#).unwrap();
    assert!(!manager(dir.path()).0.connected());
    // the Mac's own file reads the same
    std::fs::write(&file, r#"{"address":"http://127.0.0.1:20128","asked":true,"needsPassword":true,"notchPick":"a1","onNotch":true}"#).unwrap();
    assert!(manager(dir.path()).0.connected());
}
