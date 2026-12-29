// Accounts and the People list. Both are optional: KaizeNotch works exactly the same without them.
//
// An account is a username, an email and a password, kept by the sign-in service (AWS Cognito, the same
// one the Mac app uses): this program talks to it directly and never stores the password. After a log
// in it keeps one long-lived key (the refresh token) in the system's credential store (Windows
// Credential Manager, macOS Keychain) and the username in account.json next to the data.
//
// People: someone who is logged in can switch "Show me" on. Then other people see their username and
// what they are doing now: the state, the category and the time left. Never the activity's own name.
// Switching it off removes them from the list.

use crate::share::allowed_api;
use crate::store::write_atomic;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const KEYRING_SERVICE: &str = "KaizeNotch.account";
// The sign-in service and this app's public id there (not a secret: it only says "this is KaizeNotch")
pub const DEFAULT_SIGNIN: &str = "https://cognito-idp.ap-southeast-1.amazonaws.com/";
pub const CLIENT_ID: &str = "jmth9r8qvohj89tspt3m5igm4";
// The public list (kept for a few seconds by the site, so many readers cost little) and its web page
pub const DEFAULT_SITE: &str = "https://d1d0bflw5rdpts.cloudfront.net";

pub const USERNAME_MIN: usize = 3;
pub const USERNAME_MAX: usize = 20;
pub const PASSWORD_MIN: usize = 8;
// Who sees someone, like a messaging app's "last seen": nobody ("private": not in the list at all),
// the people they name ("selected"), or everyone ("anyone", also on the web page)
pub const AUDIENCES: [&str; 3] = ["private", "selected", "anyone"];
pub const ALLOW_MAX: usize = 50;
// A nudge is one of this many fixed messages (the page holds the words); never free text
pub const NUDGE_KINDS: i64 = 4;
// A nudge older than this when it is first seen is not announced (the computer was off)
pub const NUDGE_FRESH_SECS: i64 = 600;

// KAIZENOTCH_SIGNIN and KAIZENOTCH_SITE override the addresses (testing); https only, or a local server
fn address(var: &str, default: &str) -> Option<String> {
    let url = std::env::var(var).unwrap_or_else(|_| default.to_string());
    allowed_api(&url).then(|| url.trim_end_matches('/').to_string())
}

pub fn valid_username(name: &str) -> bool {
    (USERNAME_MIN..=USERNAME_MAX).contains(&name.chars().count())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// Looks enough like an email to be worth sending; the service checks it for real with a code
pub fn plausible_email(email: &str) -> bool {
    let Some((name, host)) = email.split_once('@') else {
        return false;
    };
    !name.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && email.len() <= 254
        && !email.chars().any(|c| c.is_whitespace())
        && email.matches('@').count() == 1
}

// The service's rule: 8 or more, with a small letter and a digit
pub fn password_problem(password: &str) -> Option<&'static str> {
    if password.chars().count() < PASSWORD_MIN {
        return Some("The password needs at least 8 characters.");
    }
    if !password.chars().any(|c| c.is_ascii_lowercase()) {
        return Some("The password needs a small letter.");
    }
    if !password.chars().any(|c| c.is_ascii_digit()) {
        return Some("The password needs a digit.");
    }
    None
}

// What other people may see of what is running: the state, the category and the times. The page's
// status also carries the activity's name and choice (for the owner's own shared report): the choice
// is always dropped here, and the name goes only when the owner switched that on (`with_name`), as
// "activity": the list then says "Personal · Eat".
pub const ACTIVITY_MAX: usize = 40;
pub fn people_status(status: &Value, with_name: bool) -> Value {
    let state = status["state"].as_str().unwrap_or("idle");
    if !matches!(state, "running" | "paused" | "break") {
        return json!({"state": "idle"});
    }
    let mut out = json!({"state": state});
    for key in ["remaining", "planned"] {
        if let Some(n) = status[key].as_f64() {
            out[key] = json!(n.max(0.0).round() as i64);
        }
    }
    if state != "break" {
        for key in ["category", "color"] {
            if let Some(t) = status[key].as_str().filter(|t| !t.is_empty()) {
                out[key] = json!(t.chars().take(24).collect::<String>());
            }
        }
        if with_name {
            // one line of plain text
            let name: String = status["name"]
                .as_str()
                .unwrap_or("")
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            if !name.is_empty() {
                out["activity"] = json!(name.chars().take(ACTIVITY_MAX).collect::<String>());
            }
        }
    }
    out
}

// The names someone selected, as they will be sent: real-looking usernames, each once (whatever the
// capitals), never their own. None if a name is not a username or there are too many.
pub fn clean_allow(names: &[String], me: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim();
        if !valid_username(n) {
            return None;
        }
        if !n.eq_ignore_ascii_case(me) && !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.to_string());
        }
    }
    (out.len() <= ALLOW_MAX).then_some(out)
}

// The sounds a nudge can come with, by number (the sender picks; the names are for the picker).
// 0 is the system's own notification sound, which is also what an older app's nudge gets.
pub const NUDGE_SOUND_NAMES: [&str; 6] = ["Default", "Ding", "Chimes", "Notify", "Tada", "Chord"];
pub const NUDGE_SOUNDS: i64 = NUDGE_SOUND_NAMES.len() as i64;

// A nudge to announce. `text`: the sender's own words, in place of the fixed message; `voice`: they
// sent their own sound with it (only someone who allows those ever gets them).
#[derive(Clone, Debug, PartialEq)]
pub struct Nudge {
    pub from: String,
    pub kind: i64,
    pub at: i64,
    pub sound: i64,
    pub text: String,
    pub voice: bool,
}

pub const NUDGE_TEXT_MAX: usize = 60;
// The sound the page makes of any file: WAV, mono, 16 bit, 16 kHz, 5 seconds at most (the service
// takes nothing else)
pub const VOICE_MAX: usize = 44 + 16_000 * 2 * 5;
const VOICE_BASE64_MAX: usize = VOICE_MAX.div_ceil(3) * 4;

// One line of plain text, cut to `max` characters
pub fn one_line(text: &str, max: usize) -> String {
    let plain: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    plain
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

// Does this look like a sound in base64? (it is put in a data: address for the page to play)
pub fn plausible_voice(wav: &str) -> bool {
    // "UklGR" is how "RIFF" begins
    wav.starts_with("UklGR")
        && wav.len() <= VOICE_BASE64_MAX
        && wav
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
}

// The nudge on this person's own row that has not been announced yet.
// `list` is the list as the server gives it; `seen` is when the last announced one was sent.
pub fn new_nudge(list: &Value, me: &str, seen: i64) -> Option<Nudge> {
    let now = list["now"].as_i64()?;
    let row = list["people"].as_array()?.iter().find(|p| {
        p["username"]
            .as_str()
            .is_some_and(|u| u.eq_ignore_ascii_case(me))
    })?;
    let n = &row["nudge"];
    let (from, at, kind) = (
        n["from"].as_str()?,
        n["at"].as_i64()?,
        n["kind"].as_i64().unwrap_or(0),
    );
    if !(at > seen
        && now - at < NUDGE_FRESH_SECS
        && valid_username(from)
        && (0..NUDGE_KINDS).contains(&kind))
    {
        return None;
    }
    Some(Nudge {
        from: from.to_string(),
        kind,
        at,
        // a sound this version does not know plays as the default one
        sound: n["sound"]
            .as_i64()
            .filter(|s| (0..NUDGE_SOUNDS).contains(s))
            .unwrap_or(0),
        text: one_line(n["text"].as_str().unwrap_or(""), NUDGE_TEXT_MAX),
        voice: n["voice"].as_bool().unwrap_or(false),
    })
}

// Is `new` what the list already shows, `age` seconds after `said` was delivered? A running timer
// counts down on the list by itself, so only a real change (another state or category, or a clock
// that moved by more than a few seconds) is worth sending.
pub fn says_the_same(said: &Value, age: f64, new: &Value) -> bool {
    if said["state"] != new["state"]
        || said["category"] != new["category"]
        || said["color"] != new["color"]
        || said["activity"] != new["activity"]
    {
        return false;
    }
    let (before, now) = (
        said["remaining"].as_f64().unwrap_or(0.0),
        new["remaining"].as_f64().unwrap_or(0.0),
    );
    match new["state"].as_str() {
        Some("running") | Some("break") => ((before - age) - now).abs() <= 5.0,
        Some("paused") => (before - now).abs() <= 1.0,
        _ => true,
    }
}

// What the sign-in service said, in words for the person
pub fn friendly(kind: &str, message: &str) -> String {
    match kind {
        "UsernameExistsException" => "That username is taken. Try another.".into(),
        "AliasExistsException" => "That email already has an account. Log in instead.".into(),
        "InvalidPasswordException" => {
            "The password needs at least 8 characters, with a small letter and a digit.".into()
        }
        "UserLambdaValidationException" => "Usernames are 3 to 20 letters, digits or _.".into(),
        "CodeMismatchException" => "That code is not right. Check the email and try again.".into(),
        "ExpiredCodeException" => "That code has expired. Ask for a new one.".into(),
        "NotAuthorizedException" | "UserNotFoundException" => "Wrong username or password.".into(),
        "UserNotConfirmedException" => "This account's email is not confirmed yet.".into(),
        "LimitExceededException"
        | "TooManyRequestsException"
        | "TooManyFailedAttemptsException" => {
            "Too many tries. Wait a few minutes and try again.".into()
        }
        "CodeDeliveryFailureException" => "The code could not be sent to that email.".into(),
        "InvalidParameterException" if message.to_lowercase().contains("email") => {
            "That email does not look right.".into()
        }
        "PasswordResetRequiredException" => {
            "Reset your password to log in (Forgot password).".into()
        }
        "network" => {
            "Could not reach the sign-in service. Check your internet and try again.".into()
        }
        _ => "The sign-in service had a problem. Try again in a moment.".into(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub kind: String,
    pub text: String,
}

impl Problem {
    fn new(kind: &str, message: &str) -> Problem {
        Problem {
            kind: kind.into(),
            text: friendly(kind, message),
        }
    }
    fn plain(text: &str) -> Problem {
        Problem {
            kind: "local".into(),
            text: text.into(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum LogIn {
    Done,
    NeedsCode, // the email was never confirmed: the code step comes first
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Saved {
    username: String,
    #[serde(default)]
    show: bool,
    // shown to whom ("anyone" or "selected"), and the names selected: remembered while private too
    #[serde(default = "anyone")]
    audience: String,
    #[serde(default)]
    allow: Vec<String>,
    // also show the activity's name in the list ("Personal · Eat"); off until the owner says so
    #[serde(default)]
    detail: bool,
    // people may send this person their own words and sounds; off until the owner says so
    #[serde(default)]
    custom: bool,
    // this person has a sound of their own at the service
    #[serde(default)]
    voice: bool,
    // when the newest nudge that was already announced was sent (the server's clock, seconds)
    #[serde(default)]
    nudge_seen: i64,
    // a new one for each log in, so that syncing (sync.rs) does not go on under another one
    #[serde(default)]
    login: String,
}

fn anyone() -> String {
    "anyone".to_string()
}

// What the service says about who sees this person: (shown, audience, the names selected)
fn audience_from(me: &Value) -> (bool, String, Vec<String>) {
    let show = me["show"].as_bool().unwrap_or(false);
    let audience = match me["audience"].as_str() {
        Some("selected") => "selected",
        _ => "anyone",
    };
    let allow = me["allow"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str())
                .filter(|n| valid_username(n))
                .take(ALLOW_MAX)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (show, audience.to_string(), allow)
}

struct Inner {
    saved: Option<Saved>,
    access: Option<(String, Instant)>, // the short-lived key and when to stop using it
    now_latest: Option<Value>,
    now_busy: bool,
    now_said: Option<(Value, Instant)>, // the last status that was delivered, and when
}

pub struct Account {
    signin: String,
    api: String,
    site: String,
    folder: PathBuf,
    client: reqwest::Client,
    inner: Mutex<Inner>,
}

// The long-lived key is longer than Windows Credential Manager takes in one item (2,560 bytes, and
// text is stored at two bytes a character: 1,280 characters). So it is kept in pieces, each well under
// that: "<username>", "<username>.1", "<username>.2"...
pub const KEY_PIECE_CHARS: usize = 1000;
const KEY_PIECES_MAX: usize = 8;

pub fn key_pieces(token: &str) -> Vec<String> {
    let chars: Vec<char> = token.chars().collect();
    chars
        .chunks(KEY_PIECE_CHARS)
        .map(|c| c.iter().collect())
        .collect()
}

fn piece_name(username: &str, index: usize) -> String {
    if index == 0 {
        username.to_string()
    } else {
        format!("{username}.{index}") // a username has no '.', so this is never another account
    }
}

pub fn save_key(service: &str, username: &str, token: &str) -> bool {
    delete_key(service, username);
    let pieces = key_pieces(token);
    if pieces.is_empty() || pieces.len() > KEY_PIECES_MAX {
        return false;
    }
    let ok = pieces.iter().enumerate().all(|(i, piece)| {
        keyring::Entry::new(service, &piece_name(username, i))
            .and_then(|e| e.set_password(piece))
            .is_ok()
    });
    if !ok {
        delete_key(service, username); // never leave half a key behind
    }
    ok
}

pub fn read_key(service: &str, username: &str) -> Option<String> {
    let mut token = String::new();
    for i in 0..KEY_PIECES_MAX {
        match keyring::Entry::new(service, &piece_name(username, i)).and_then(|e| e.get_password())
        {
            Ok(piece) => token.push_str(&piece),
            Err(_) => break,
        }
    }
    (!token.is_empty()).then_some(token)
}

pub fn delete_key(service: &str, username: &str) {
    for i in 0..KEY_PIECES_MAX {
        if let Ok(e) = keyring::Entry::new(service, &piece_name(username, i)) {
            let _ = e.delete_credential();
        }
    }
}

enum ApiError {
    SignedOut,
    NotShown,
    Refused,
    Gone,
    TooSoon,
    Other,
}

impl Account {
    // None when an address is not allowed (a bad override)
    pub fn new(api: String, folder: PathBuf) -> Option<Account> {
        let signin = address("KAIZENOTCH_SIGNIN", DEFAULT_SIGNIN)?;
        let site = address("KAIZENOTCH_SITE", DEFAULT_SITE)?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        let saved: Option<Saved> = std::fs::read_to_string(folder.join("account.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .filter(|s: &Saved| valid_username(&s.username))
            .filter(|s: &Saved| read_key(KEYRING_SERVICE, &s.username).is_some());
        Some(Account {
            signin,
            api,
            site,
            folder,
            client,
            inner: Mutex::new(Inner {
                saved,
                access: None,
                now_latest: None,
                now_busy: false,
                now_said: None,
            }),
        })
    }

    pub fn people_page(&self) -> String {
        format!("{}/people", self.site)
    }

    pub fn view(&self) -> Value {
        let i = self.inner.lock().unwrap();
        match &i.saved {
            Some(s) => {
                json!({"available": true, "signedIn": true, "username": s.username, "show": s.show,
                    "audience": if s.show { s.audience.as_str() } else { "private" }, "allow": s.allow,
                    "detail": s.detail, "custom": s.custom, "voice": s.voice})
            }
            None => {
                json!({"available": true, "signedIn": false, "show": false, "audience": "private", "allow": []})
            }
        }
    }

    fn shown(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .is_some_and(|s| s.show)
    }

    fn persist(&self) {
        let saved = self.inner.lock().unwrap().saved.clone();
        match saved {
            Some(s) => {
                if let Ok(text) = serde_json::to_string_pretty(&s) {
                    let _ = write_atomic(&self.folder.join("account.json"), text.as_bytes());
                }
            }
            None => {
                let _ = std::fs::remove_file(self.folder.join("account.json"));
            }
        }
    }

    // This computer forgets the account (the account itself stays, for another log in)
    fn forget(&self) {
        let old = {
            let mut i = self.inner.lock().unwrap();
            i.access = None;
            i.now_said = None;
            i.saved.take()
        };
        if let Some(s) = old {
            delete_key(KEYRING_SERVICE, &s.username);
        }
        self.persist();
    }

    // ---- the sign-in service ----

    async fn signin(&self, action: &str, body: Value) -> Result<Value, Problem> {
        let started = Instant::now();
        let result = self.signin_call(action, body).await;
        let reached = !matches!(&result, Err(p) if p.kind == "network");
        crate::speed::since(&self.folder, &format!("signin {action}"), started, reached);
        result
    }

    async fn signin_call(&self, action: &str, body: Value) -> Result<Value, Problem> {
        let resp = self
            .client
            .post(format!("{}/", self.signin))
            .header("Content-Type", "application/x-amz-json-1.1")
            .header(
                "X-Amz-Target",
                format!("AWSCognitoIdentityProviderService.{action}"),
            )
            .body(body.to_string())
            .send()
            .await
            .map_err(|_| Problem::new("network", ""))?;
        let ok = resp.status().is_success();
        let reply: Value = resp.json().await.unwrap_or(Value::Null);
        if ok {
            return Ok(reply);
        }
        // "__type" is the kind, sometimes with a prefix ending in '#'
        let kind = reply["__type"].as_str().unwrap_or("");
        let kind = kind.rsplit('#').next().unwrap_or(kind);
        Err(Problem::new(kind, reply["message"].as_str().unwrap_or("")))
    }

    pub async fn sign_up(
        &self,
        username: &str,
        email: &str,
        password: &str,
    ) -> Result<(), Problem> {
        if !valid_username(username) {
            return Err(Problem::plain(
                "Usernames are 3 to 20 letters, digits or _.",
            ));
        }
        if !plausible_email(email) {
            return Err(Problem::plain("That email does not look right."));
        }
        if let Some(p) = password_problem(password) {
            return Err(Problem::plain(p));
        }
        self.signin(
            "SignUp",
            json!({"ClientId": CLIENT_ID, "Username": username, "Password": password,
                   "UserAttributes": [{"Name": "email", "Value": email}]}),
        )
        .await
        .map(|_| ())
    }

    pub async fn confirm(&self, username: &str, code: &str) -> Result<(), Problem> {
        self.signin(
            "ConfirmSignUp",
            json!({"ClientId": CLIENT_ID, "Username": username, "ConfirmationCode": code.trim()}),
        )
        .await
        .map(|_| ())
    }

    pub async fn resend(&self, username: &str) -> Result<(), Problem> {
        self.signin(
            "ResendConfirmationCode",
            json!({"ClientId": CLIENT_ID, "Username": username}),
        )
        .await
        .map(|_| ())
    }

    pub async fn forgot(&self, username: &str) -> Result<(), Problem> {
        if username.trim().is_empty() {
            return Err(Problem::plain("Type your username or email first."));
        }
        self.signin(
            "ForgotPassword",
            json!({"ClientId": CLIENT_ID, "Username": username.trim()}),
        )
        .await
        .map(|_| ())
    }

    pub async fn reset(&self, username: &str, code: &str, password: &str) -> Result<(), Problem> {
        if let Some(p) = password_problem(password) {
            return Err(Problem::plain(p));
        }
        self.signin(
            "ConfirmForgotPassword",
            json!({"ClientId": CLIENT_ID, "Username": username.trim(), "ConfirmationCode": code.trim(), "Password": password}),
        )
        .await
        .map(|_| ())
    }

    // With the username or the email. On success this computer remembers the account.
    pub async fn log_in(&self, name: &str, password: &str) -> Result<LogIn, Problem> {
        if name.trim().is_empty() || password.is_empty() {
            return Err(Problem::plain("Type your username and password."));
        }
        let reply = match self
            .signin(
                "InitiateAuth",
                json!({"ClientId": CLIENT_ID, "AuthFlow": "USER_PASSWORD_AUTH",
                       "AuthParameters": {"USERNAME": name.trim(), "PASSWORD": password}}),
            )
            .await
        {
            Ok(r) => r,
            Err(p) if p.kind == "UserNotConfirmedException" => return Ok(LogIn::NeedsCode),
            Err(p) => return Err(p),
        };
        let auth = &reply["AuthenticationResult"];
        let (Some(access), Some(refresh)) =
            (auth["AccessToken"].as_str(), auth["RefreshToken"].as_str())
        else {
            return Err(Problem::new("", ""));
        };
        // who this is (the name may have been an email) and whether they are shown
        let me = self
            .people_call(reqwest::Method::GET, "people/me", None, access)
            .await
            .map_err(|_| Problem::new("", ""))?;
        let Some(username) = me["username"].as_str().filter(|u| valid_username(u)) else {
            return Err(Problem::new("", ""));
        };
        // the same person logging in again keeps this computer's choice about the activity's name
        let detail = self
            .inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .is_some_and(|s| s.detail && s.username.eq_ignore_ascii_case(username));
        self.forget();
        if !save_key(KEYRING_SERVICE, username, refresh) {
            return Err(Problem::plain(
                "Could not save the log in in the system credential store.",
            ));
        }
        {
            let mut i = self.inner.lock().unwrap();
            let (show, audience, allow) = audience_from(&me);
            i.saved = Some(Saved {
                username: username.to_string(),
                show,
                audience,
                allow,
                detail,
                custom: me["custom"].as_bool().unwrap_or(false),
                voice: me["voice"].as_bool().unwrap_or(false),
                nudge_seen: 0,
                login: uuid::Uuid::new_v4().to_string(),
            });
            i.access = Some((access.to_string(), expiry(auth)));
        }
        self.persist();
        Ok(LogIn::Done)
    }

    // The short-lived key, renewed with the long-lived one when it is about to run out.
    // None: not logged in, or the service could not be reached. A refused key logs this computer out.
    async fn access(&self) -> Option<String> {
        let username = {
            let i = self.inner.lock().unwrap();
            if let Some((token, until)) = &i.access {
                if Instant::now() < *until {
                    return Some(token.clone());
                }
            }
            i.saved.as_ref()?.username.clone()
        };
        let refresh = read_key(KEYRING_SERVICE, &username)?;
        match self
            .signin(
                "InitiateAuth",
                json!({"ClientId": CLIENT_ID, "AuthFlow": "REFRESH_TOKEN_AUTH", "AuthParameters": {"REFRESH_TOKEN": refresh}}),
            )
            .await
        {
            Ok(reply) => {
                let auth = &reply["AuthenticationResult"];
                let token = auth["AccessToken"].as_str()?.to_string();
                self.inner.lock().unwrap().access = Some((token.clone(), expiry(auth)));
                Some(token)
            }
            Err(p) if p.kind == "NotAuthorizedException" || p.kind == "UserNotFoundException" => {
                self.forget(); // logged out everywhere, or the account is gone
                None
            }
            Err(_) => None,
        }
    }

    // An error, still logged in, when the service could not take this person off the People list.
    // anyway: log out all the same (the name then stays in the list).
    pub async fn log_out(&self, anyway: bool) -> Result<(), Problem> {
        // leave the list first: nobody should stay shown with a status that can no longer change
        // (a log in that was refused for good has been forgotten by then: nothing left to do)
        if self.shown() && self.set_show(false).await.is_err() && self.shown() && !anyway {
            return Err(Problem::plain("KaizeNotch could not take you off the People list, so your name still shows there. Check your internet and try again. If you log out anyway, your name stays in the list until you log in again and choose Private."));
        }
        let username = self
            .inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .map(|s| s.username.clone());
        if let Some(refresh) = username.and_then(|u| read_key(KEYRING_SERVICE, &u)) {
            let _ = self
                .signin(
                    "RevokeToken",
                    json!({"ClientId": CLIENT_ID, "Token": refresh}),
                )
                .await;
        }
        self.forget();
        Ok(())
    }

    // The account is deleted at the sign-in service, and its row in the list with it
    pub async fn delete_account(&self) -> Result<(), Problem> {
        let Some(token) = self.access().await else {
            return Err(Problem::plain("Log in again first."));
        };
        if self
            .people_call(
                reqwest::Method::PUT,
                "people/me",
                Some(json!({"show": false})),
                &token,
            )
            .await
            .is_err()
        {
            return Err(Problem::new("network", ""));
        }
        // the synced sessions first: once the account is gone nobody can delete them any more
        // (closing: nor may another device add any in the minutes until its key is refused)
        match self
            .sessions(reqwest::Method::DELETE, "sessions?closing=1", None)
            .await
        {
            Err(p) if p.kind != "gone" => return Err(p),
            _ => {}
        }
        // a username that was changed is given up too (best effort: an unknown route is fine)
        let _ = self
            .people_call(reqwest::Method::DELETE, "people/name", None, &token)
            .await;
        // ...and so is their own nudge sound
        let _ = self
            .people_call(reqwest::Method::DELETE, "people/voice", None, &token)
            .await;
        self.signin("DeleteUser", json!({"AccessToken": token}))
            .await?;
        self.forget();
        Ok(())
    }

    // ---- People ----

    async fn people_call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        token: &str,
    ) -> Result<Value, ApiError> {
        let step = path.split('?').next().unwrap_or(path);
        let (started, what) = (Instant::now(), format!("{method} {step}"));
        let result = self.people_call_once(method, path, body, token).await;
        // "ok" means the service answered (also with a no): the time is the service's speed
        let reached = !matches!(result, Err(ApiError::Other));
        crate::speed::since(&self.folder, &what, started, reached);
        result
    }

    async fn people_call_once(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        token: &str,
    ) -> Result<Value, ApiError> {
        let resp = self
            .client
            .request(method, format!("{}/{}", self.api, path))
            .header("Content-Type", "application/json")
            .header("Authorization", format!("Bearer {token}"))
            .body(body.map(|b| b.to_string()).unwrap_or_default())
            .send()
            .await
            .map_err(|_| ApiError::Other)?;
        match resp.status().as_u16() {
            200..=299 => Ok(resp.json().await.unwrap_or(Value::Null)),
            401 => Err(ApiError::SignedOut),
            403 => Err(ApiError::Refused),
            404 => Err(ApiError::Gone),
            409 => Err(ApiError::NotShown),
            429 => Err(ApiError::TooSoon),
            _ => Err(ApiError::Other),
        }
    }

    // Which log in this is; None when nobody is logged in
    pub fn login(&self) -> Option<String> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.saved.as_ref().map(|s| s.login.clone())
    }

    // Synced sessions (sync.rs): a person's own, on all their devices. A key the service no longer takes is
    // renewed once.
    pub async fn sessions(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Problem> {
        let mut again = true;
        loop {
            let Some(token) = self.access().await else {
                let signed_in = self.inner.lock().unwrap().saved.is_some();
                return Err(if signed_in {
                    Problem::new("network", "")
                } else {
                    Problem::plain("Log in again first.")
                });
            };
            return match self
                .people_call(method.clone(), path, body.clone(), &token)
                .await
            {
                Ok(said) => Ok(said),
                Err(ApiError::SignedOut) => {
                    self.inner.lock().unwrap().access = None;
                    if std::mem::take(&mut again) {
                        continue;
                    }
                    Err(Problem::plain("Log in again first."))
                }
                Err(ApiError::Gone) => Err(Problem {
                    kind: "gone".into(),
                    text: "Syncing is not available yet. Try again later.".into(),
                }),
                Err(ApiError::TooSoon) => Err(Problem::plain(
                    "That was a lot for one day. It goes on tomorrow.",
                )),
                Err(_) => Err(Problem::new("network", "")),
            };
        }
    }

    // Leave the list (private), keeping the names that were selected for next time
    pub async fn set_show(&self, on: bool) -> Result<(), Problem> {
        let (audience, allow) = {
            let i = self.inner.lock().unwrap();
            match i.saved.as_ref() {
                Some(s) => (s.audience.clone(), s.allow.clone()),
                None => (anyone(), Vec::new()),
            }
        };
        self.set_audience(if on { &audience } else { "private" }, &allow)
            .await
    }

    // Who sees me: "private" (leave the list), "selected" (only `allow`) or "anyone"
    pub async fn set_audience(&self, audience: &str, allow: &[String]) -> Result<(), Problem> {
        if !AUDIENCES.contains(&audience) {
            return Err(Problem::plain("That did not work. Try again."));
        }
        let (me, custom) = self
            .inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .map(|s| (s.username.clone(), s.custom))
            .unwrap_or_default();
        let Some(allow) = clean_allow(allow, &me) else {
            return Err(Problem::plain(if allow.len() > ALLOW_MAX {
                "You can select up to 50 people."
            } else {
                "Usernames are 3 to 20 letters, digits or _."
            }));
        };
        let Some(token) = self.access().await else {
            return Err(Problem::plain("Log in again first."));
        };
        let private = audience == "private";
        let body = if private {
            json!({"show": false})
        } else {
            json!({"show": true, "audience": audience, "allow": allow, "custom": custom})
        };
        match self
            .people_call(reqwest::Method::PUT, "people/me", Some(body), &token)
            .await
        {
            Ok(said) => {
                // The service must confirm the choice. One that does not know "selected" would show
                // this person to everyone: leave the list at once instead.
                if audience == "selected" && said["audience"].as_str() != Some("selected") {
                    let _ = self
                        .people_call(
                            reqwest::Method::PUT,
                            "people/me",
                            Some(json!({"show": false})),
                            &token,
                        )
                        .await;
                    {
                        let mut i = self.inner.lock().unwrap();
                        if let Some(s) = i.saved.as_mut() {
                            s.show = false;
                        }
                        i.now_said = None;
                    }
                    self.persist();
                    return Err(Problem::plain(
                        "That choice is not available yet. You are private for now; try again later.",
                    ));
                }
                {
                    let mut i = self.inner.lock().unwrap();
                    if let Some(s) = i.saved.as_mut() {
                        s.show = !private;
                        if !private {
                            s.audience = audience.to_string();
                        }
                        s.allow = allow; // remembered while private too
                    }
                    i.now_said = None; // a new row starts with nothing on it
                }
                self.persist();
                Ok(())
            }
            Err(ApiError::SignedOut) => {
                self.inner.lock().unwrap().access = None;
                Err(Problem::plain("Log in again first."))
            }
            Err(_) => Err(Problem::new("network", "")),
        }
    }

    // Also show the activity's name in the list, or not. Kept on this computer; the next status says it.
    pub fn set_detail(&self, on: bool) {
        {
            let mut i = self.inner.lock().unwrap();
            if let Some(s) = i.saved.as_mut() {
                s.detail = on;
            }
            i.now_said = None;
        }
        self.persist();
    }

    // A new username. The service keeps it (the account still logs in with its email or its first
    // username); this computer moves its saved key to the new name.
    pub async fn rename(&self, new: &str) -> Result<(), Problem> {
        let new = new.trim().trim_start_matches('@');
        if !valid_username(new) {
            return Err(Problem::plain(
                "Usernames are 3 to 20 letters, digits or _.",
            ));
        }
        let old = self
            .inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .map(|s| s.username.clone())
            .unwrap_or_default();
        if new == old {
            return Err(Problem::plain("That is your username already."));
        }
        let Some(token) = self.access().await else {
            return Err(Problem::plain("Log in again first."));
        };
        let said = match self
            .people_call(
                reqwest::Method::PUT,
                "people/name",
                Some(json!({"username": new})),
                &token,
            )
            .await
        {
            Ok(said) => said,
            Err(ApiError::NotShown) => {
                return Err(Problem::plain("That username is taken. Try another."))
            }
            Err(ApiError::TooSoon) => {
                return Err(Problem::plain(
                    "You just changed it. Wait a minute and try again.",
                ))
            }
            Err(ApiError::Gone) => {
                return Err(Problem::plain(
                    "Changing a username is not available yet. Try again later.",
                ))
            }
            Err(ApiError::SignedOut) => {
                self.inner.lock().unwrap().access = None;
                return Err(Problem::plain("Log in again first."));
            }
            Err(_) => return Err(Problem::new("network", "")),
        };
        let Some(name) = said["username"].as_str().filter(|u| valid_username(u)) else {
            return Err(Problem::new("", ""));
        };
        // the saved key moves with the name (Windows reads "Nik" and "nik" as one name: when only
        // capitals changed there is nothing to move, and nothing may be deleted)
        if !old.eq_ignore_ascii_case(name) {
            let moved = read_key(KEYRING_SERVICE, &old)
                .is_some_and(|key| save_key(KEYRING_SERVICE, name, &key));
            if !moved {
                // the name did change at the service; this computer just has to log in again
                self.forget();
                return Err(Problem::plain(
                    "Your username was changed, but this computer could not keep the log in. Log in again.",
                ));
            }
            delete_key(KEYRING_SERVICE, &old);
        }
        {
            let mut i = self.inner.lock().unwrap();
            if let Some(s) = i.saved.as_mut() {
                s.username = name.to_string();
            }
            i.now_said = None;
        }
        self.persist();
        Ok(())
    }

    // Tap someone in the list: one of the fixed messages reaches their pill. Both must be shown.
    // `text` (own words) and `voice` (own sound) only reach someone who allows them.
    pub async fn nudge(
        &self,
        to: &str,
        kind: i64,
        sound: i64,
        text: &str,
        voice: bool,
    ) -> Result<(), Problem> {
        if !valid_username(to)
            || !(0..NUDGE_KINDS).contains(&kind)
            || !(0..NUDGE_SOUNDS).contains(&sound)
        {
            return Err(Problem::plain("That did not work. Try again."));
        }
        if !self.shown() {
            return Err(Problem::plain(
                "Switch on “Who sees me” first, so they can see who it is from.",
            ));
        }
        let Some(token) = self.access().await else {
            return Err(Problem::plain("Log in again first."));
        };
        let mut body = json!({"to": to, "kind": kind, "sound": sound});
        let text = one_line(text, NUDGE_TEXT_MAX);
        if !text.is_empty() {
            body["text"] = json!(text);
        }
        if voice {
            body["voice"] = json!(true);
        }
        match self
            .people_call(reqwest::Method::POST, "people/nudge", Some(body), &token)
            .await
        {
            Ok(_) => Ok(()),
            Err(ApiError::Refused) => Err(Problem::plain(
                "They take only the fixed messages and sounds.",
            )),
            Err(ApiError::TooSoon) => Err(Problem::plain("Give it a moment before the next one.")),
            Err(ApiError::NotShown) => Err(Problem::plain(
                "Switch on “Who sees me” first, so they can see who it is from.",
            )),
            Err(ApiError::Gone) => Err(Problem::plain("They are no longer in the list.")),
            Err(ApiError::SignedOut) => {
                self.inner.lock().unwrap().access = None;
                Err(Problem::plain("Log in again first."))
            }
            Err(ApiError::Other) => Err(Problem::new("network", "")),
        }
    }

    // Was this person nudged since the last look? Only while shown (nobody can nudge someone hidden).
    // It reads this person's own view of the list.
    pub async fn check_nudge(&self) -> Option<Nudge> {
        let (me, seen) = {
            let i = self.inner.lock().unwrap();
            let s = i.saved.as_ref().filter(|s| s.show)?;
            (s.username.clone(), s.nudge_seen)
        };
        let list = self.people().await.ok()?;
        let nudge = new_nudge(&list, &me, seen)?;
        {
            let mut i = self.inner.lock().unwrap();
            if let Some(s) = i.saved.as_mut() {
                s.nudge_seen = nudge.at;
            }
        }
        self.persist();
        Some(nudge)
    }

    // The sound that came with the newest nudge, in base64. None: there is none (any more).
    pub async fn nudge_voice(&self) -> Option<String> {
        let token = self.access().await?;
        let said = self
            .people_call(reqwest::Method::GET, "people/voice", None, &token)
            .await
            .ok()?;
        let wav = said["wav"].as_str()?;
        plausible_voice(wav).then(|| wav.to_string())
    }

    // This person's own nudge sound: a new one (base64), or None to remove it
    pub async fn set_voice(&self, wav: Option<&str>) -> Result<(), Problem> {
        if wav.is_some_and(|w| !plausible_voice(w)) {
            return Err(Problem::plain("That sound could not be used."));
        }
        let Some(token) = self.access().await else {
            return Err(Problem::plain("Log in again first."));
        };
        let (method, body) = match wav {
            Some(w) => (reqwest::Method::PUT, Some(json!({"wav": w}))),
            None => (reqwest::Method::DELETE, None),
        };
        match self.people_call(method, "people/voice", body, &token).await {
            Ok(_) => {
                if let Some(s) = self.inner.lock().unwrap().saved.as_mut() {
                    s.voice = wav.is_some();
                }
                self.persist();
                Ok(())
            }
            Err(ApiError::TooSoon) => Err(Problem::plain(
                "You just changed it. Wait a moment and try again.",
            )),
            Err(ApiError::Gone) => Err(Problem::plain(
                "Own sounds are not available yet. Try again later.",
            )),
            Err(ApiError::SignedOut) => {
                self.inner.lock().unwrap().access = None;
                Err(Problem::plain("Log in again first."))
            }
            Err(_) => Err(Problem::new("network", "")),
        }
    }

    // May people send this person their own words and sounds? While private it is only remembered
    // (there is no row to say it on); it goes out with the next "who sees me".
    pub async fn set_custom(&self, on: bool) -> Result<(), Problem> {
        if self.shown() {
            let Some(token) = self.access().await else {
                return Err(Problem::plain("Log in again first."));
            };
            let said = self
                .people_call(
                    reqwest::Method::PUT,
                    "people/me",
                    Some(json!({"show": true, "custom": on})),
                    &token,
                )
                .await
                .map_err(|_| Problem::new("network", ""))?;
            if said["custom"].as_bool() != Some(on) {
                return Err(Problem::plain(
                    "Own messages are not available yet. Try again later.",
                ));
            }
        }
        if let Some(s) = self.inner.lock().unwrap().saved.as_mut() {
            s.custom = on;
        }
        self.persist();
        Ok(())
    }

    // The people this person may see: logged in, the service gives their own view (everyone shown to
    // anyone, and the people who selected them). Without a log in, or if that fails, the public list.
    pub async fn people(&self) -> Result<Value, Problem> {
        let signed_in = self.inner.lock().unwrap().saved.is_some();
        if signed_in {
            if let Some(token) = self.access().await {
                match self
                    .people_call(reqwest::Method::GET, "people", None, &token)
                    .await
                {
                    Ok(list) if list["people"].is_array() => return Ok(list),
                    Err(ApiError::SignedOut) => self.inner.lock().unwrap().access = None,
                    _ => {}
                }
            }
        }
        self.public_people().await
    }

    // Everyone who chose to be shown to anyone. Public (the site keeps it for a few seconds).
    async fn public_people(&self) -> Result<Value, Problem> {
        let started = Instant::now();
        let resp = self
            .client
            .get(format!("{}/api/people", self.site))
            .send()
            .await;
        crate::speed::since(&self.folder, "GET site/api/people", started, resp.is_ok());
        let resp = resp.map_err(|_| Problem::new("network", ""))?;
        if !resp.status().is_success() {
            return Err(Problem::plain(
                "The list could not be loaded. Try again in a moment.",
            ));
        }
        resp.json()
            .await
            .map_err(|_| Problem::plain("The list could not be loaded. Try again in a moment."))
    }

    // What is running now, for the list. Only while logged in and shown. The newest status wins: if
    // several arrive while one is being sent, only the last goes out next.
    // false = it could not be delivered (true also when there was nothing to do).
    pub async fn now(&self, status: &Value) -> bool {
        if !self.shown() {
            return true;
        }
        let with_name = self
            .inner
            .lock()
            .unwrap()
            .saved
            .as_ref()
            .is_some_and(|s| s.detail);
        let status = people_status(status, with_name);
        {
            let mut i = self.inner.lock().unwrap();
            // the page repeats its status every 30 seconds; the list counts down by itself, so a
            // repeat that says nothing new is not sent
            if i.now_latest.is_none() {
                if let Some((said, at)) = &i.now_said {
                    if says_the_same(said, at.elapsed().as_secs_f64(), &status) {
                        return true;
                    }
                }
            }
            i.now_latest = Some(status);
            if i.now_busy {
                return true;
            }
            i.now_busy = true;
        }
        let (mut tries, mut delivered) = (0, true);
        loop {
            let next = {
                let mut i = self.inner.lock().unwrap();
                let next = i.now_latest.take();
                if next.is_none() {
                    i.now_busy = false;
                }
                next
            };
            let Some(status) = next else { break };
            let Some(token) = self.access().await else {
                self.inner.lock().unwrap().now_busy = false;
                return false;
            };
            match self
                .people_call(
                    reqwest::Method::PUT,
                    "people/now",
                    Some(status.clone()),
                    &token,
                )
                .await
            {
                Ok(_) => {
                    tries = 0;
                    delivered = true;
                    self.inner.lock().unwrap().now_said = Some((status, Instant::now()));
                }
                Err(ApiError::TooSoon) if tries < 3 => {
                    tries += 1;
                    {
                        let mut i = self.inner.lock().unwrap();
                        if i.now_latest.is_none() {
                            i.now_latest = Some(status);
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(3300)).await;
                }
                Err(ApiError::NotShown) => {
                    // removed from the list elsewhere (another computer): this one follows
                    {
                        let mut i = self.inner.lock().unwrap();
                        if let Some(s) = i.saved.as_mut() {
                            s.show = false;
                        }
                    }
                    self.persist();
                    tries = 0;
                }
                Err(ApiError::SignedOut) => {
                    self.inner.lock().unwrap().access = None; // ask for a new key next time
                    tries = 0;
                    delivered = false;
                }
                Err(_) => {
                    tries = 0;
                    delivered = false;
                }
            }
        }
        delivered
    }
}

// A minute early, so a key is never used in its last seconds
fn expiry(auth: &Value) -> Instant {
    let secs = auth["ExpiresIn"].as_u64().unwrap_or(3600);
    Instant::now() + Duration::from_secs(secs.saturating_sub(60).max(30))
}

#[cfg(test)]
pub mod testing {
    use super::*;

    // ---- a stand-in for both services: answers in the order of `script`, and keeps what was asked ----

    pub type Script = Vec<(&'static str, u16, Value)>;
    pub type Asked = std::sync::Arc<Mutex<Vec<(String, Value)>>>;

    // One line of the script: the route ("InitiateAuth", "PUT people/me"), the HTTP status, the answer
    pub fn stand_in(script: Script) -> (String, Asked) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked: Asked = Default::default();
        let log = asked.clone();
        std::thread::spawn(move || {
            for (route, status, answer) in script {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut line, mut size, mut action) = (String::new(), 0, String::new());
                reader.read_line(&mut line).unwrap();
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    let header = header.trim().to_string();
                    let Some((name, value)) = header.split_once(": ") else {
                        break;
                    };
                    match name.to_lowercase().as_str() {
                        "content-length" => size = value.parse().unwrap(),
                        "x-amz-target" => action = value.rsplit('.').next().unwrap().into(),
                        _ => {}
                    }
                }
                let mut body = vec![0; size];
                reader.read_exact(&mut body).unwrap();
                let mut words = line.split(' ');
                let what = if action.is_empty() {
                    let method = words.next().unwrap();
                    format!("{method} {}", words.next().unwrap().trim_start_matches('/'))
                } else {
                    action
                };
                let known = what == route;
                log.lock()
                    .unwrap()
                    .push((what, serde_json::from_slice(&body).unwrap_or(Value::Null)));
                let (status, text) = if known {
                    (status, answer.to_string())
                } else {
                    (500, format!("expected {route}"))
                };
                write!(
                    stream,
                    "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                )
                .unwrap();
            }
        });
        (url, asked)
    }

    pub fn wait<T>(work: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(work)
    }

    // Someone who is logged in, with a key that is still good
    pub fn logged_in(script: Script) -> (tempfile::TempDir, Account, Asked) {
        let dir = tempfile::tempdir().unwrap();
        let (url, asked) = stand_in(script);
        let mut a = Account::new(url.clone(), dir.path().to_path_buf()).unwrap();
        a.signin = url;
        {
            let mut i = a.inner.lock().unwrap();
            i.saved = Some(Saved {
                username: "test_user_sync".into(),
                ..Saved::default()
            });
            i.access = Some(("t".into(), Instant::now() + Duration::from_secs(600)));
        }
        (dir, a, asked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_key_is_cut_into_pieces_windows_can_hold() {
        // Windows Credential Manager: 2,560 bytes an item, two bytes a character
        let token: String = "abcdefghij".repeat(430); // 4,300 characters, longer than a real key
        let pieces = key_pieces(&token);
        assert_eq!(pieces.len(), 5);
        assert!(pieces.iter().all(|p| p.encode_utf16().count() * 2 <= 2560));
        assert_eq!(pieces.concat(), token);
        assert_eq!(key_pieces("short"), vec!["short".to_string()]);
        assert_eq!(piece_name("Aqmal", 0), "Aqmal"); // the first piece keeps the plain name
        assert_eq!(piece_name("Aqmal", 2), "Aqmal.2");
    }

    // The real credential store of the machine the test runs on (Windows Credential Manager on the
    // Windows build machine, the Keychain on a Mac): a key as long as a real one goes in and comes out.
    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn a_long_key_survives_the_real_credential_store() {
        let (service, user) = ("KaizeNotch.account.test", "test_user_long_key");
        let token: String = "0123456789abcdefABCDEF-_".repeat(125); // 3,000 characters
        if !save_key(service, user, &token) {
            // a build machine with no credential store at all: nothing to prove here
            if cfg!(windows) {
                panic!("Windows must be able to store a long key");
            }
            return;
        }
        assert_eq!(read_key(service, user).as_deref(), Some(token.as_str()));
        // a shorter key written over a longer one leaves no old pieces behind
        assert!(save_key(service, user, "short-key"));
        assert_eq!(read_key(service, user).as_deref(), Some("short-key"));
        delete_key(service, user);
        assert_eq!(read_key(service, user), None);
    }

    // Nobody answers at these addresses: the name is still in the list, so the log in stays
    #[test]
    fn logging_out_says_so_when_the_name_is_still_in_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let nobody = "http://127.0.0.1:1".to_string();
        let mut a = Account::new(nobody.clone(), dir.path().to_path_buf()).unwrap();
        a.signin = nobody;
        {
            let mut i = a.inner.lock().unwrap();
            i.saved = Some(Saved {
                username: "test_user_log_out".into(),
                show: true,
                ..Saved::default()
            });
            i.access = Some(("t".into(), Instant::now() + Duration::from_secs(60)));
        }
        tauri::async_runtime::block_on(async {
            assert!(a.log_out(false).await.is_err());
            assert_eq!(a.view()["signedIn"], true);
            assert!(a.log_out(true).await.is_ok());
            assert_eq!(a.view()["signedIn"], false);
        });
    }

    #[test]
    fn selected_names_are_cleaned() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // each once whatever the capitals, never myself, spaces around a name do not matter
        assert_eq!(
            clean_allow(&names(&["sara_99", "SARA_99", " Hakim ", "aqmal"]), "Aqmal"),
            Some(names(&["sara_99", "Hakim"]))
        );
        assert_eq!(clean_allow(&[], "Aqmal"), Some(vec![]));
        assert_eq!(clean_allow(&names(&["not a name!"]), "Aqmal"), None);
        assert_eq!(clean_allow(&names(&["ab"]), "Aqmal"), None);
        let many: Vec<String> = (0..=ALLOW_MAX).map(|i| format!("user_{i}")).collect();
        assert_eq!(clean_allow(&many, "Aqmal"), None);
        assert_eq!(
            clean_allow(&many[..ALLOW_MAX], "Aqmal").map(|v| v.len()),
            Some(ALLOW_MAX)
        );
    }

    #[test]
    fn who_sees_me_is_read_from_the_service_and_old_files() {
        // an account file from before audiences: shown means shown to anyone
        let old: Saved = serde_json::from_str(r#"{"username":"Aqmal","show":true}"#).unwrap();
        assert_eq!((old.audience.as_str(), old.allow.len()), ("anyone", 0));
        let me = json!({"username": "Aqmal", "show": true, "audience": "selected", "allow": ["sara_99", "<b>", 7]});
        assert_eq!(
            audience_from(&me),
            (true, "selected".to_string(), vec!["sara_99".to_string()])
        );
        // an older service says only "show"
        assert_eq!(
            audience_from(&json!({"show": true})),
            (true, "anyone".to_string(), vec![])
        );
        assert!(!audience_from(&json!({"show": false, "audience": "private", "allow": []})).0);
    }

    #[test]
    fn usernames_are_plain() {
        for good in ["abc", "Aqmal", "sara_99", "A2345678901234567890"] {
            assert!(valid_username(good), "{good}");
        }
        for bad in [
            "",
            "ab",
            "A23456789012345678901",
            "a b",
            "nik@mail.com",
            "<b>x</b>",
            "名前名前",
        ] {
            assert!(!valid_username(bad), "{bad}");
        }
    }

    #[test]
    fn emails_are_only_roughly_checked() {
        for good in ["a@b.co", "first.last+tag@uni.edu.my"] {
            assert!(plausible_email(good), "{good}");
        }
        for bad in [
            "", "a", "a@b", "@b.co", "a@.co", "a@b.", "a b@c.co", "a@b@c.co",
        ] {
            assert!(!plausible_email(bad), "{bad}");
        }
    }

    #[test]
    fn passwords_follow_the_services_rule() {
        assert!(password_problem("abc12345").is_none());
        assert!(password_problem("abc1234").is_some()); // too short
        assert!(password_problem("ABCD1234").is_some()); // no small letter
        assert!(password_problem("abcdefgh").is_some()); // no digit
    }

    #[test]
    fn the_activitys_name_never_goes_to_the_list() {
        let page = json!({"state": "running", "name": "Secret thesis", "detail": "chapter 4",
                          "category": "Academic", "color": "#3987e5", "remaining": 899.6, "planned": 25});
        let out = people_status(&page, false);
        assert_eq!(
            out,
            json!({"state": "running", "category": "Academic", "color": "#3987e5", "remaining": 900, "planned": 25})
        );
        assert!(!out.to_string().contains("Secret"));
    }

    #[test]
    fn the_activitys_name_goes_only_when_the_owner_switched_it_on() {
        let page = json!({"state": "running", "name": "  Eat\n lunch ", "detail": "chapter 4",
                          "category": "Personal", "color": "#3987e5", "remaining": 600, "planned": 25});
        let out = people_status(&page, true);
        assert_eq!(out["activity"], "Eat lunch");
        assert!(!out.to_string().contains("chapter")); // the choice never goes
        let long = json!({"state": "paused", "name": "x".repeat(90), "remaining": 5});
        assert_eq!(
            people_status(&long, true)["activity"]
                .as_str()
                .unwrap()
                .len(),
            ACTIVITY_MAX
        );
        // a break has no activity, and an empty name is not sent
        let rest = json!({"state": "break", "name": "Break", "remaining": 120});
        assert!(people_status(&rest, true).get("activity").is_none());
        let blank = json!({"state": "running", "name": " ", "remaining": 120});
        assert!(people_status(&blank, true).get("activity").is_none());
        // a new activity in the same category is news for the list
        let (a, b) = (
            json!({"state": "running", "category": "Personal", "activity": "Eat", "remaining": 600}),
            json!({"state": "running", "category": "Personal", "activity": "Gym", "remaining": 600}),
        );
        assert!(says_the_same(&a, 0.0, &a));
        assert!(!says_the_same(&a, 0.0, &b));
    }

    #[test]
    fn a_break_says_no_category_and_anything_else_is_idle() {
        let rest = people_status(
            &json!({"state": "break", "name": "Break", "category": "Academic", "remaining": 120, "planned": 5}),
            false,
        );
        assert_eq!(
            rest,
            json!({"state": "break", "remaining": 120, "planned": 5})
        );
        assert_eq!(
            people_status(&json!({"state": "dancing"}), false),
            json!({"state": "idle"})
        );
        assert_eq!(people_status(&json!({}), false), json!({"state": "idle"}));
        assert_eq!(
            people_status(&json!({"state": "idle", "category": "x"}), false),
            json!({"state": "idle"})
        );
    }

    #[test]
    fn a_repeat_that_says_nothing_new_is_not_sent() {
        let said = json!({"state": "running", "category": "Academic", "color": "#3987e5", "remaining": 900, "planned": 25});
        // 30 seconds later the page repeats it with 30 seconds less: the list already shows that
        let later = json!({"state": "running", "category": "Academic", "color": "#3987e5", "remaining": 870, "planned": 25});
        assert!(says_the_same(&said, 30.0, &later));
        // five minutes were added, it was paused, or another category: those are news
        assert!(!says_the_same(
            &said,
            30.0,
            &json!({"state": "running", "category": "Academic", "color": "#3987e5", "remaining": 1170})
        ));
        assert!(!says_the_same(
            &said,
            30.0,
            &json!({"state": "paused", "category": "Academic", "color": "#3987e5", "remaining": 870})
        ));
        assert!(!says_the_same(
            &said,
            30.0,
            &json!({"state": "running", "category": "Soul", "color": "#3987e5", "remaining": 870})
        ));
        assert!(!says_the_same(&said, 30.0, &json!({"state": "idle"})));
        assert!(says_the_same(
            &json!({"state": "idle"}),
            500.0,
            &json!({"state": "idle"})
        ));
        let paused = json!({"state": "paused", "remaining": 400});
        assert!(says_the_same(&paused, 600.0, &paused));
    }

    #[test]
    fn only_something_like_a_sound_is_played() {
        assert!(plausible_voice("UklGRiQAAABXQVZF"));
        assert!(!plausible_voice("data:text/html,UklGR"));
        assert!(!plausible_voice("UklGR\"><script>"));
        assert!(!plausible_voice(
            &("UklGR".to_string() + &"A".repeat(300_000))
        ));
    }

    #[test]
    fn a_nudge_is_announced_once_and_only_while_fresh() {
        let list = |at: i64| {
            json!({"now": 10_000, "people": [
            {"username": "sara_99", "state": "idle"},
            {"username": "Aqmal", "state": "idle", "nudge": {"from": "sara_99", "at": at, "kind": 2}}]})
        };
        assert_eq!(
            new_nudge(&list(9_990), "aqmal", 0),
            Some(Nudge {
                from: "sara_99".into(),
                kind: 2,
                at: 9_990,
                sound: 0, // no sound named (an older app): the default
                text: String::new(),
                voice: false
            })
        );
        // own words are one short line; anything but `true` is no own sound
        let own = json!({"now": 10_000, "people": [{"username": "Aqmal", "nudge":
            {"from": "sara_99", "at": 9_990, "kind": 0, "text": format!(" jom\n study {}", "x".repeat(90)), "voice": true}}]});
        let n = new_nudge(&own, "Aqmal", 0).unwrap();
        assert!(n.text.starts_with("jom study x") && n.text.len() == NUDGE_TEXT_MAX && n.voice);
        // the sound the sender picked comes along; one this version does not know is the default
        let with = |sound: Value| {
            json!({"now": 10_000, "people": [
            {"username": "Aqmal", "nudge": {"from": "sara_99", "at": 9_990, "kind": 1, "sound": sound}}]})
        };
        assert_eq!(new_nudge(&with(json!(4)), "Aqmal", 0).unwrap().sound, 4);
        assert_eq!(new_nudge(&with(json!(99)), "Aqmal", 0).unwrap().sound, 0);
        assert_eq!(
            new_nudge(&with(json!("tada.wav")), "Aqmal", 0)
                .unwrap()
                .sound,
            0
        );
        assert_eq!(new_nudge(&list(9_990), "Aqmal", 9_990), None); // already announced
        assert_eq!(new_nudge(&list(9_000), "Aqmal", 0), None); // old news: the computer was off
        assert_eq!(new_nudge(&list(9_990), "sara_99", 0), None); // it was not for her
        assert_eq!(new_nudge(&list(9_990), "nobody", 0), None);
    }

    #[test]
    fn a_nudge_with_anything_odd_in_it_is_dropped() {
        let odd = |from: &str, kind: i64| json!({"now": 100, "people": [{"username": "Aqmal", "nudge": {"from": from, "at": 90, "kind": kind}}]});
        assert_eq!(new_nudge(&odd("<img src=x>", 0), "Aqmal", 0), None);
        assert_eq!(new_nudge(&odd("sara_99", 77), "Aqmal", 0), None);
        assert!(new_nudge(&odd("sara_99", 3), "Aqmal", 0).is_some());
    }

    #[test]
    fn a_long_category_is_cut() {
        let out = people_status(
            &json!({"state": "paused", "category": "C".repeat(80), "remaining": 5}),
            false,
        );
        assert_eq!(out["category"].as_str().unwrap().len(), 24);
    }

    #[test]
    fn the_services_answers_become_plain_words() {
        assert!(friendly("UsernameExistsException", "").contains("taken"));
        assert!(friendly("CodeMismatchException", "").contains("code"));
        // a wrong name and a wrong password read the same: nobody learns which usernames exist
        assert_eq!(
            friendly("NotAuthorizedException", ""),
            friendly("UserNotFoundException", "")
        );
        // nothing from the service is passed on as it came
        assert!(!friendly("SomethingNew", "internal detail 123").contains("internal"));
    }
}
