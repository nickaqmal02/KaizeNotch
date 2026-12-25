// AI quota (optional): how much of each AI account's limit is left, and a glow while an AI request
// runs, both read from a 9router the owner runs. Same behaviour as StudyNotch on the Mac
// (NotchCore/NineRouter.swift), and the same ninerouter.json.
//
// Off until the owner connects it. The dashboard password lives in the system's credential store
// (Windows Credential Manager, macOS Keychain); the address and the choices live in ninerouter.json.
// Nothing read here is uploaded: it is not in the shared report and not in the People list.
//
// These are 9router's own dashboard calls, which it does not publish as an API. They can change with
// any 9router update, so anything unexpected becomes "unavailable" and never stops the pill.

use crate::store::write_atomic;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const KEYRING_SERVICE: &str = "KaizeNotch.9router";
pub const DEFAULT_ADDRESS: &str = "http://127.0.0.1:20128";
// Every 5 minutes. 9router keeps a provider's answer for 5 minutes too, so asking more often would
// show nothing newer, only make 9router ask the provider again.
const EVERY: Duration = Duration::from_secs(300);
// 9router did not answer (it may still be starting with the computer): try again sooner than that
const EVERY_WHEN_DOWN: Duration = Duration::from_secs(60);
// 9router pings its live stream every 25 seconds, so this much silence means it is gone
const STREAM_SILENCE: Duration = Duration::from_secs(90);
const MAX_ACCOUNTS: usize = 12;
const MAX_LINE: usize = 8 * 1024 * 1024; // one message of the live stream, at most

const WRONG_PASSWORD: &str = "Wrong password";
const OLD_PASSWORD: &str = "The saved password no longer works. Connect again.";
const NO_PASSWORD: &str = "The password is missing. Connect again.";
const NOT_ANSWERING: &str = "9router is not answering";

// MARK: what is shown

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub name: String,          // as 9router names it: "session (5h)", "weekly (7d)"
    pub label: String,         // "5h", "Week"
    pub left: f64,             // percent left, 0 to 100
    pub left_text: String,     // "33% left", "no limit", "$13.16 left"
    pub reset_at: Option<i64>, // milliseconds since 1970
    pub unlimited: bool,
    pub money: Option<f64>, // a prepaid balance in US dollars: shown as dollars, not a percentage
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub id: String, // the connection's id in 9router
    pub provider: String,
    pub label: String, // "Claude", or "Codex · work" when there are two
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub note: Option<String>, // why there is nothing to show
}

// What the pill says: "Codex 5h" and "10%"; left (0 to 100) picks the colour
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OnPill {
    pub label: String,
    pub value: String,
    pub left: f64,
}

// MARK: the rules (plain functions, tested)

fn this_computer(host: &str) -> bool {
    ["127.0.0.1", "localhost", "[::1]"].contains(&host)
}

// What the owner typed, as the base address to call. Plain http only for this computer itself:
// anywhere else the password would cross the network readable, so it has to be https.
pub fn address(text: &str) -> Option<Url> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let full = if t.contains("://") {
        t.to_string()
    } else {
        format!("http://{t}")
    };
    let mut url = Url::parse(&full).ok()?;
    let host = url.host_str()?.to_string();
    let allowed = url.scheme() == "https" || (url.scheme() == "http" && this_computer(&host));
    if !allowed || host.is_empty() {
        return None;
    }
    url.set_path("");
    url.set_query(None);
    url.set_fragment(None);
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Some(url)
}

fn address_text(url: &Url) -> String {
    url.as_str().trim_end_matches('/').to_string()
}

// The auth_token cookie out of a log in's Set-Cookie header
pub fn auth_cookie(header: &str) -> Option<String> {
    header
        .split([',', ';'])
        .map(str::trim)
        .find(|part| {
            part.strip_prefix("auth_token=")
                .is_some_and(|v| !v.is_empty() && !v.contains(char::is_whitespace))
        })
        .map(str::to_string)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub id: String,
    pub provider: String,
    pub name: String,
}

// The accounts worth asking about: the active ones
pub fn connections(json: &Value) -> Vec<Connection> {
    let Some(list) = json["connections"].as_array() else {
        return Vec::new();
    };
    list.iter()
        .filter(|c| c["isActive"].as_bool() != Some(false))
        .filter_map(|c| {
            let id = c["id"].as_str().filter(|s| !s.is_empty())?;
            Some(Connection {
                id: id.to_string(),
                provider: c["provider"].as_str()?.to_string(),
                name: c["name"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

fn number(v: &Value) -> Option<f64> {
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    n.filter(|n| n.is_finite())
}

// ISO 8601, or seconds or milliseconds since 1970; as milliseconds
fn moment(v: &Value) -> Option<i64> {
    if let Some(d) = v
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
    {
        return Some(d.timestamp_millis());
    }
    let n = number(v).filter(|n| *n > 0.0)?;
    Some(if n > 1e12 { n } else { n * 1000.0 } as i64)
}

// "Balance (USD)": money left on a prepaid account, where a percentage means nothing
fn is_money(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("balance") || n.contains("(usd)")
}

// The short session first, then the week, then the rest
fn order(name: &str) -> u8 {
    let n = name.to_lowercase();
    if n.starts_with("session") {
        0
    } else if n == "weekly" || n == "weekly (7d)" {
        1
    } else if n.contains("session") {
        2
    } else {
        3
    }
}

pub fn percent(v: f64) -> String {
    format!("{}%", v.floor() as i64)
}

pub fn dollars(v: f64) -> String {
    if v < 10.0 {
        format!("${v:.2}")
    } else {
        format!("${v:.0}")
    }
}

// A provider's message, cut to fit one line
fn short(text: &str) -> String {
    let one = text.replace('\n', " ").trim().to_string();
    if one.chars().count() > 70 {
        one.chars().take(69).collect::<String>() + "…"
    } else {
        one
    }
}

// One account's answer from /api/usage/<id>. None = this kind of account has no limits to show
// (9router says so for plain API keys), so it is left out rather than shown as a problem.
pub fn quota(json: &Value, id: &str, provider: &str, label: &str) -> Option<Quota> {
    let mut windows = Vec::new();
    for (name, w) in json["quotas"].as_object().into_iter().flatten() {
        let unlimited = w["unlimited"].as_bool().unwrap_or(false);
        let (used, total) = (number(&w["used"]), number(&w["total"]));
        let remaining = number(&w["remaining"]);
        let left = match (number(&w["remainingPercentage"]), remaining, total, used) {
            (Some(p), ..) => p,
            (None, Some(r), Some(t), _) if t > 0.0 => r / t * 100.0,
            (None, _, _, Some(u)) => 100.0 - u,
            _ if unlimited => 100.0,
            _ => continue,
        }
        .clamp(0.0, 100.0);
        let money = if is_money(name) {
            remaining.or_else(|| total.map(|t| t - used.unwrap_or(0.0)))
        } else {
            None
        };
        windows.push(Window {
            name: name.clone(),
            label: window_label(name),
            left,
            left_text: match money {
                Some(m) => format!("${m:.2} left"),
                None if unlimited => "no limit".into(),
                None => format!("{} left", percent(left)),
            },
            reset_at: moment(&w["resetAt"]),
            unlimited,
            money,
        });
    }
    windows.sort_by(|a, b| (order(&a.name), &a.name).cmp(&(order(&b.name), &b.name)));
    let message = json["message"].as_str().or(json["error"].as_str());
    let note = if windows.is_empty() {
        if message.is_some_and(|m| {
            m.to_lowercase()
                .contains("not available for this connection")
        }) {
            return None;
        }
        Some(message.map_or("No limits reported".into(), short))
    } else {
        None
    };
    Some(Quota {
        id: id.into(),
        provider: provider.into(),
        label: label.into(),
        plan: json["plan"].as_str().map(str::to_string),
        windows,
        note,
    })
}

// The window closest to running out, across these accounts
pub fn tightest<'a>(
    quotas: impl IntoIterator<Item = &'a Quota>,
) -> Option<(&'a Quota, &'a Window)> {
    quotas
        .into_iter()
        .flat_map(|q| q.windows.iter().map(move |w| (q, w)))
        .filter(|(_, w)| !w.unlimited && w.money.is_none())
        .min_by(|a, b| a.1.left.total_cmp(&b.1.left))
}

// The pill's line: the picked account's lowest limit (or its balance), or the lowest of all when
// nothing is picked. An account that is no longer in 9router counts as nothing picked.
pub fn on_pill(quotas: &[Quota], pick: Option<&str>) -> Option<OnPill> {
    let known = pick.filter(|p| quotas.iter().any(|q| q.id == *p));
    let pool: Vec<&Quota> = quotas
        .iter()
        .filter(|q| known.map_or(true, |p| q.id == p))
        .collect();
    if let Some((q, w)) = tightest(pool.iter().copied()) {
        return Some(OnPill {
            label: format!("{} {}", q.label, w.label),
            value: percent(w.left),
            left: w.left,
        });
    }
    pool.iter().find_map(|q| {
        let m = q.windows.iter().find_map(|w| w.money)?;
        Some(OnPill {
            label: q.label.clone(),
            value: format!("${m:.2}"),
            left: 100.0,
        })
    })
}

// From 9router's live stream: the providers with a request running right now.
// activeRequests = [{"model":"claude-opus-5-5","provider":"claude","account":"nick","count":1}]
pub fn working(json: &Value) -> BTreeSet<String> {
    json["activeRequests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| number(&r["count"]).unwrap_or(1.0) > 0.0)
        .filter_map(|r| r["provider"].as_str())
        .filter(|p| !p.is_empty())
        .map(str::to_lowercase)
        .collect()
}

// "session (5h)" → "5h", "weekly opus (7d)" → "Opus week", "review_weekly" → "Review week"
pub fn window_label(name: &str) -> String {
    if is_money(name) {
        return "Balance".into();
    }
    let mut n = name.to_lowercase().replace('_', " ");
    if let (Some(a), Some(b)) = (n.find('('), n.find(')')) {
        let inside: String = n
            .get(a + 1..b)
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let length = inside
            .strip_suffix(['h', 'd'])
            .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
        if length {
            n = format!("{}{}", &n[..a], &n[b + 1..]).trim().to_string();
            if n == "session" {
                return inside;
            }
        }
    }
    let n = n.replace("weekly", "week");
    let mut words: Vec<&str> = n.split_whitespace().collect();
    if words.len() > 1 && words[0] == "week" {
        words.rotate_left(1); // "week opus" reads better as "opus week"
    }
    capital(&words.join(" "))
}

fn capital(text: &str) -> String {
    let mut c = text.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn provider_name(provider: &str) -> String {
    match provider.to_lowercase().as_str() {
        "gemini-cli" => "Gemini".into(),
        "github" => "Copilot".into(),
        "glm" => "GLM".into(),
        "zai" => "Z.ai".into(),
        "deepseek" => "DeepSeek".into(),
        _ => capital(provider),
    }
}

// Each account's label: the provider, plus the account's own name when one provider has several
pub fn labels(list: &[Connection]) -> BTreeMap<String, String> {
    list.iter()
        .map(|c| {
            let base = provider_name(&c.provider);
            let several = list.iter().filter(|o| o.provider == c.provider).count() > 1;
            let name = c.name.trim();
            let label = if several && !name.is_empty() {
                format!("{base} · {name}")
            } else {
                base
            };
            (c.id.clone(), label)
        })
        .collect()
}

// MARK: the password

// Where the password is kept: the system's credential store, or (in tests) anywhere else
pub trait Secrets: Send + Sync {
    fn save(&self, address: &str, password: &str) -> bool;
    fn read(&self, address: &str) -> Option<String>;
    fn delete(&self, address: &str);
}

pub struct CredentialStore;

impl CredentialStore {
    fn entry(address: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(KEYRING_SERVICE, address).ok()
    }
}

impl Secrets for CredentialStore {
    fn save(&self, address: &str, password: &str) -> bool {
        Self::entry(address).is_some_and(|e| e.set_password(password).is_ok())
    }
    fn read(&self, address: &str) -> Option<String> {
        Self::entry(address)?.get_password().ok()
    }
    fn delete(&self, address: &str) {
        if let Some(e) = Self::entry(address) {
            let _ = e.delete_credential();
        }
    }
}

// MARK: the manager

fn yes() -> bool {
    true
}

// ninerouter.json, the same as the Mac's
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    address: Option<String>,
    #[serde(default)]
    asked: bool, // the one-time "9router is running here" offer was answered
    #[serde(default = "yes")]
    needs_password: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    on_notch: Option<bool>, // the limit on the pill; never chosen = yes
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notch_pick: Option<String>, // which account the pill shows; none = whichever is lowest
    #[serde(default, skip_serializing_if = "Option::is_none")]
    glow: Option<bool>, // glow while an AI request runs; never chosen = yes
}

impl Default for Saved {
    fn default() -> Saved {
        Saved {
            address: None,
            asked: false,
            needs_password: true,
            on_notch: None,
            notch_pick: None,
            glow: None,
        }
    }
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    // goes up with every connect and disconnect: an answer that was asked for before that is dropped
    turn: u64,
    stream_turn: u64, // the same for the live stream, which also restarts when the glow is switched
    cookie: Option<String>,
    problem: Option<String>,
    quotas: Vec<Quota>,
    cost_today: Option<f64>,
    cost_week: Option<f64>,
    updated: Option<i64>, // milliseconds since 1970
    tried: Option<Instant>,
    busy: bool,
    working: BTreeSet<String>,
    // the password was refused: do not keep trying it by itself (9router locks out repeated failures)
    refused: bool,
}

type Listener = Box<dyn Fn() + Send + Sync>;

pub struct NineRouter {
    file: PathBuf,
    secrets: Box<dyn Secrets>,
    inner: Mutex<Inner>,
    stream: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    changed: Mutex<Option<Listener>>,
}

struct Answer {
    code: u16,
    json: Value,
    cookie: Option<String>,
}

// What one refresh or one connection to the stream works with
#[derive(Clone)]
struct Target {
    base: Url,
    needs_password: bool,
    turn: u64,
}

// The connection to one 9router. No redirects: the password goes to the address that was typed and
// nowhere else. A 9router on this computer is never reached through a proxy.
fn client(base: &Url, stream: bool) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none());
    b = if stream {
        b.read_timeout(STREAM_SILENCE)
    } else {
        b.timeout(Duration::from_secs(15))
    };
    if base.host_str().is_some_and(this_computer) {
        b = b.no_proxy();
    }
    b.build().map_err(|_| NOT_ANSWERING.to_string())
}

async fn call(
    client: &reqwest::Client,
    url: Url,
    cookie: Option<&str>,
    post: Option<Value>,
) -> Result<Answer, String> {
    let mut req = match &post {
        Some(body) => client.post(url).json(body),
        None => client.get(url),
    }
    .header("Accept", "application/json");
    if let Some(c) = cookie {
        req = req.header("Cookie", c);
    }
    let resp = req.send().await.map_err(|_| NOT_ANSWERING.to_string())?;
    let cookie = resp
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(auth_cookie);
    let code = resp.status().as_u16();
    let bytes = resp.bytes().await.map_err(|_| NOT_ANSWERING.to_string())?;
    Ok(Answer {
        code,
        json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        cookie,
    })
}

fn path(base: &Url, path: &str) -> Url {
    let mut url = base.clone();
    url.set_path(path);
    url
}

fn usage_url(base: &Url, id: &str, force: bool) -> Url {
    let mut url = path(base, "/api/usage");
    if let Ok(mut parts) = url.path_segments_mut() {
        parts.push(id); // whatever is in the id, it stays one part of the address
    }
    url.set_query(force.then_some("force=1"));
    url
}

fn cost_url(base: &Url, period: &str) -> Url {
    let mut url = path(base, "/api/usage/stats");
    url.set_query(Some(&format!("period={period}")));
    url
}

async fn log_in(client: &reqwest::Client, base: &Url, password: &str) -> Result<String, String> {
    let body = json!({ "password": password });
    let a = call(client, path(base, "/api/auth/login"), None, Some(body)).await?;
    if a.code == 401 || a.code == 403 {
        return Err(WRONG_PASSWORD.into());
    }
    a.cookie
        .filter(|_| a.code == 200 && a.json["success"] == json!(true))
        .ok_or_else(|| format!("9router did not accept the log in (code {})", a.code))
}

impl NineRouter {
    pub fn new(folder: PathBuf, secrets: Box<dyn Secrets>) -> NineRouter {
        let file = folder.join("ninerouter.json");
        let mut saved: Saved = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        // the file is plain text that another program could have changed: the same rule as when typed
        saved.address = saved
            .address
            .and_then(|a| address(&a))
            .map(|u| address_text(&u));
        NineRouter {
            file,
            secrets,
            inner: Mutex::new(Inner {
                saved,
                ..Inner::default()
            }),
            stream: Mutex::new(None),
            changed: Mutex::new(None),
        }
    }

    // Called after anything the page shows has changed
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.changed.lock().unwrap() = Some(Box::new(f));
    }

    fn tell(&self) {
        if let Some(f) = self.changed.lock().unwrap().as_ref() {
            f();
        }
    }

    pub fn connected(&self) -> bool {
        self.inner.lock().unwrap().saved.address.is_some()
    }

    pub fn dashboard(&self) -> Option<String> {
        let i = self.inner.lock().unwrap();
        let base = address(i.saved.address.as_deref()?)?;
        Some(path(&base, "/dashboard").to_string())
    }

    fn persist(&self, saved: &Saved) {
        if let Ok(text) = serde_json::to_string_pretty(saved) {
            let _ = write_atomic(&self.file, text.as_bytes());
        }
    }

    // What the page needs, in one piece
    pub fn view(&self) -> Value {
        let i = self.inner.lock().unwrap();
        let on = i.saved.on_notch.unwrap_or(true);
        let pick = i
            .saved
            .notch_pick
            .as_deref()
            .filter(|p| i.quotas.iter().any(|q| q.id == *p));
        json!({
            "available": true,
            "connected": i.saved.address.is_some(),
            "address": i.saved.address,
            "defaultAddress": DEFAULT_ADDRESS,
            "problem": i.problem,
            "quotas": i.quotas,
            "lowest": tightest(&i.quotas).map(|(_, w)| w.left),
            "onPill": if on { on_pill(&i.quotas, pick) } else { None },
            "showOnPill": on,
            "pick": pick,
            "glow": i.saved.glow.unwrap_or(true),
            "glowing": glowing(&i, pick),
            "costToday": i.cost_today.map(dollars),
            "costWeek": i.cost_week.map(dollars),
            "updated": i.updated,
            "busy": i.busy,
        })
    }

    // MARK: the owner's choices

    // "off", "lowest", or an account's id
    pub fn set_on_pill(&self, choice: &str) {
        let saved = {
            let mut i = self.inner.lock().unwrap();
            i.saved.on_notch = Some(choice != "off");
            if choice != "off" {
                i.saved.notch_pick = (choice != "lowest").then(|| choice.to_string());
            }
            i.saved.clone()
        };
        self.persist(&saved);
        self.tell();
    }

    pub fn set_glow(self: &Arc<Self>, on: bool) {
        let saved = {
            let mut i = self.inner.lock().unwrap();
            i.saved.glow = Some(on);
            i.saved.clone()
        };
        self.persist(&saved);
        self.start_stream();
        self.tell();
    }

    // Is a 9router running on this computer that the owner has not been asked about? (asked once, ever)
    pub async fn should_offer(&self) -> bool {
        {
            let i = self.inner.lock().unwrap();
            if i.saved.asked || i.saved.address.is_some() {
                return false;
            }
        }
        let Some(base) = address(DEFAULT_ADDRESS) else {
            return false;
        };
        let Ok(c) = client(&base, false) else {
            return false;
        };
        call(&c, path(&base, "/api/health"), None, None)
            .await
            .is_ok_and(|a| a.code == 200)
    }

    pub fn offer_answered(&self) {
        let saved = {
            let mut i = self.inner.lock().unwrap();
            i.saved.asked = true;
            i.saved.clone()
        };
        self.persist(&saved);
    }

    // MARK: connect, disconnect

    // Checks every step, so the form can say exactly what went wrong
    pub async fn connect(self: &Arc<Self>, text: &str, password: &str) -> Result<(), String> {
        let base = address(text).ok_or_else(|| {
            format!("Type an address like {DEFAULT_ADDRESS}. A 9router on another computer needs https://.")
        })?;
        let name = address_text(&base);
        let c = client(&base, false)?;
        let health = call(&c, path(&base, "/api/health"), None, None).await;
        if !health.is_ok_and(|a| a.code == 200) {
            return Err(format!("No 9router answered at {name}. Is it running?"));
        }
        let needs = call(&c, path(&base, "/api/settings/require-login"), None, None)
            .await
            .ok()
            .and_then(|a| a.json["requireLogin"].as_bool())
            .unwrap_or(true);
        let cookie = if needs {
            if password.is_empty() {
                return Err("Type your 9router dashboard password.".into());
            }
            Some(log_in(&c, &base, password).await?)
        } else {
            None
        };
        let list = call(&c, path(&base, "/api/providers"), cookie.as_deref(), None).await?;
        if list.code != 200 {
            return Err(format!(
                "Logged in, but 9router did not list its accounts (code {}).",
                list.code
            ));
        }
        if !needs {
            self.secrets.delete(&name);
        } else if !self.secrets.save(&name, password) {
            return Err("Could not save the password in the system credential store.".into());
        }
        let (saved, before) = {
            let mut i = self.inner.lock().unwrap();
            let before = i.saved.address.take().filter(|a| *a != name);
            let saved = Saved {
                address: Some(name),
                asked: true,
                needs_password: needs,
                ..i.saved.clone()
            };
            *i = Inner {
                saved: saved.clone(),
                cookie,
                turn: i.turn + 1,
                stream_turn: i.stream_turn,
                ..Inner::default()
            };
            (saved, before)
        };
        if let Some(old) = before {
            self.secrets.delete(&old);
        }
        self.persist(&saved);
        self.refresh(false).await;
        self.start_stream();
        Ok(())
    }

    pub fn disconnect(self: &Arc<Self>) {
        let (saved, old) = {
            let mut i = self.inner.lock().unwrap();
            let old = i.saved.address.take();
            i.saved.asked = true;
            *i = Inner {
                saved: i.saved.clone(),
                turn: i.turn + 1,
                stream_turn: i.stream_turn,
                ..Inner::default()
            };
            (i.saved.clone(), old)
        };
        if let Some(old) = old {
            self.secrets.delete(&old);
        }
        self.persist(&saved);
        self.start_stream(); // ends the one that is running
        self.tell();
    }

    // MARK: refresh

    fn target(&self) -> Option<Target> {
        let i = self.inner.lock().unwrap();
        Some(Target {
            base: address(i.saved.address.as_deref()?)?,
            needs_password: i.saved.needs_password,
            turn: i.turn,
        })
    }

    // The log in to use: the one there is, or a new one with the saved password
    async fn cookie(&self, c: &reqwest::Client, t: &Target) -> Result<Option<String>, String> {
        if !t.needs_password {
            return Ok(None);
        }
        let have = self.inner.lock().unwrap().cookie.clone();
        if have.is_some() {
            return Ok(have);
        }
        let password = self
            .secrets
            .read(&address_text(&t.base))
            .ok_or(NO_PASSWORD)?;
        let result = log_in(c, &t.base, &password).await;
        let mut i = self.inner.lock().unwrap();
        match result {
            Ok(cookie) => {
                if i.turn == t.turn {
                    i.cookie = Some(cookie.clone());
                }
                Ok(Some(cookie))
            }
            Err(e) if e == WRONG_PASSWORD => {
                if i.turn == t.turn {
                    i.refused = true;
                }
                Err(OLD_PASSWORD.into())
            }
            Err(e) => Err(e),
        }
    }

    fn drop_cookie(&self, t: &Target) {
        let mut i = self.inner.lock().unwrap();
        if i.turn == t.turn {
            i.cookie = None;
        }
    }

    // A dashboard call; logs in again once if the log in has run out
    async fn get(&self, c: &reqwest::Client, t: &Target, url: Url) -> Result<Answer, String> {
        let cookie = self.cookie(c, t).await?;
        let a = call(c, url.clone(), cookie.as_deref(), None).await?;
        if a.code != 401 || !t.needs_password {
            return Ok(a);
        }
        self.drop_cookie(t);
        let cookie = self.cookie(c, t).await?;
        call(c, url, cookie.as_deref(), None).await
    }

    async fn ask(&self, t: &Target, force: bool) -> Result<Found, String> {
        let c = client(&t.base, false)?;
        let list = self.get(&c, t, path(&t.base, "/api/providers")).await?;
        if list.code != 200 {
            return Err(format!("9router answered {}", list.code));
        }
        let mut accounts = connections(&list.json);
        accounts.truncate(MAX_ACCOUNTS);
        let labels = labels(&accounts);
        let mut quotas = Vec::new();
        for a in &accounts {
            let label = labels.get(&a.id).cloned().unwrap_or_default();
            match self.get(&c, t, usage_url(&t.base, &a.id, force)).await {
                Ok(r) => quotas.extend(quota(&r.json, &a.id, &a.provider, &label)),
                Err(_) => quotas.push(Quota {
                    id: a.id.clone(),
                    provider: a.provider.clone(),
                    label,
                    plan: None,
                    windows: Vec::new(),
                    note: Some("Unavailable".into()),
                }),
            }
        }
        let mut costs = [None, None];
        for (cost, period) in costs.iter_mut().zip(["today", "7d"]) {
            if let Ok(a) = self.get(&c, t, cost_url(&t.base, period)).await {
                *cost = number(&a.json["totalCost"]);
            }
        }
        Ok(Found { quotas, costs })
    }

    // force: ask the providers now, past 9router's own 5-minute memory (the Refresh button)
    pub async fn refresh(&self, force: bool) {
        let Some(t) = self.target() else { return };
        {
            let mut i = self.inner.lock().unwrap();
            if i.busy || i.turn != t.turn {
                return;
            }
            i.busy = true;
            i.tried = Some(Instant::now());
        }
        self.tell();
        let found = self.ask(&t, force).await;
        {
            let mut i = self.inner.lock().unwrap();
            if i.turn != t.turn {
                return; // disconnected, or another 9router, in the meantime
            }
            i.busy = false;
            match found {
                Ok(f) => {
                    i.quotas = f.quotas;
                    [i.cost_today, i.cost_week] = f.costs;
                    i.updated = Some(chrono::Utc::now().timestamp_millis());
                    i.problem = None;
                    i.refused = false;
                }
                Err(e) => i.problem = Some(e),
            }
        }
        self.tell();
    }

    // Opening the AI tab: only if the last look is more than a minute old
    pub async fn refresh_if_old(&self) {
        let recent = {
            let i = self.inner.lock().unwrap();
            i.refused
                || i.tried
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        };
        if !recent {
            self.refresh(false).await;
        }
    }

    fn due(&self) -> bool {
        let i = self.inner.lock().unwrap();
        let wait = if i.problem.is_some() {
            EVERY_WHEN_DOWN
        } else {
            EVERY
        };
        i.saved.address.is_some() && !i.refused && i.tried.map_or(true, |t| t.elapsed() >= wait)
    }

    // Runs as long as the app does
    pub async fn keep_fresh(self: Arc<Self>) {
        if self.connected() {
            self.refresh(false).await; // before the stream, so there is only one log in
            self.start_stream();
        }
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            if self.due() {
                self.refresh(false).await;
            }
        }
    }

    // MARK: the live stream (the glow)

    // Keeps 9router's live stream open while connected and the glow is on
    fn start_stream(self: &Arc<Self>) {
        let mut task = self.stream.lock().unwrap();
        if let Some(old) = task.take() {
            old.abort();
        }
        let mine = {
            let mut i = self.inner.lock().unwrap();
            i.stream_turn += 1;
            i.working.clear();
            if i.saved.address.is_none() || !i.saved.glow.unwrap_or(true) {
                return;
            }
            i.stream_turn
        };
        let me = self.clone();
        *task = Some(tauri::async_runtime::spawn(async move {
            let mut wait = 2;
            loop {
                let refused = me.inner.lock().unwrap().refused;
                let heard = !refused && me.listen(mine).await;
                me.set_working(mine, BTreeSet::new());
                wait = if heard { 2 } else { (wait * 2).min(120) }; // back off while it fails
                tokio::time::sleep(Duration::from_secs(wait)).await;
            }
        }));
    }

    fn set_working(&self, mine: u64, now: BTreeSet<String>) {
        {
            let mut i = self.inner.lock().unwrap();
            if i.stream_turn != mine || i.working == now {
                return;
            }
            i.working = now;
        }
        self.tell();
    }

    // One connection to /api/usage/stream; true when it said something before it ended
    async fn listen(&self, mine: u64) -> bool {
        let Some(t) = self.target() else { return false };
        let (Ok(quick), Ok(c)) = (client(&t.base, false), client(&t.base, true)) else {
            return false;
        };
        let Ok(cookie) = self.cookie(&quick, &t).await else {
            return false;
        };
        let mut req = c
            .get(path(&t.base, "/api/usage/stream"))
            .header("Accept", "text/event-stream");
        if let Some(cookie) = cookie {
            req = req.header("Cookie", cookie);
        }
        let Ok(mut resp) = req.send().await else {
            return false;
        };
        if resp.status() == 401 {
            self.drop_cookie(&t);
        }
        if resp.status() != 200 {
            return false;
        }
        let (mut heard, mut rest) = (false, Vec::new());
        while let Ok(Some(bytes)) = resp.chunk().await {
            rest.extend_from_slice(&bytes);
            while let Some(end) = rest.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = rest.drain(..=end).collect();
                if let Some(data) = line.strip_prefix(b"data:") {
                    heard = true;
                    let json = serde_json::from_slice(data).unwrap_or(Value::Null);
                    self.set_working(mine, working(&json));
                }
            }
            if rest.len() > MAX_LINE {
                break;
            }
        }
        heard
    }
}

struct Found {
    quotas: Vec<Quota>,
    costs: [Option<f64>; 2],
}

// The provider glowing now: the picked account's, or any when nothing is picked; None = no glow
fn glowing(i: &Inner, pick: Option<&str>) -> Option<String> {
    if !i.saved.glow.unwrap_or(true) {
        return None;
    }
    if let Some(q) = pick.and_then(|p| i.quotas.iter().find(|q| q.id == p)) {
        let provider = q.provider.to_lowercase();
        return i.working.contains(&provider).then_some(provider);
    }
    if i.working.contains("claude") {
        return Some("claude".into());
    }
    i.working.first().cloned()
}

#[cfg(test)]
#[path = "ninerouter_tests.rs"]
mod tests;
