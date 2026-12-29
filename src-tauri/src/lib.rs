// KaizeNotch: the study notch for Windows (and any desktop Tauri runs on).
// A small pill at the top centre of the screen; hover it to open the panel. The tray icon holds the
// report, sharing and quit. The timer itself runs in the page (ui/app.js); Rust owns the files, the
// report, sharing, the window and the tray.

pub mod account;
pub mod autostart;
pub mod ninerouter;
pub mod prayer;
pub mod report;
pub mod share;
pub mod speed;
pub mod store;
pub mod sync;

use chrono::Local;
use serde::Serialize;
use share::{Share, View};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store::{CustomCategory, NewSession, Store, Subject};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewWindow};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;

// Pill and panel sizes (logical pixels)
const PILL: (f64, f64) = (200.0, 36.0); // until the page has measured what the pill says
const PILL_MIN_WIDTH: f64 = 120.0; // the page asks for the width it needs, up to the panel's
const PANEL_WIDTH: f64 = 440.0;
// The window is a little larger than the shape it shows (and transparent there): room at the sides and
// below for the shape to settle on its spring, for its ears and for the glow. No more than that: the
// transparent part can keep clicks from what is under it.
const SIDE: f64 = 12.0;
const BELOW_PILL: f64 = 6.0;
const BELOW_PILL_GLOW: f64 = 12.0; // while an AI request runs: room for the glow around the pill
const BELOW_PANEL: f64 = 16.0;
const TRAY_ID: &str = "kaizenotch";

pub struct App {
    folder: PathBuf,
    share: Option<Arc<Share>>,
    account: Option<Arc<account::Account>>, // optional log in and the People list
    sync: Arc<sync::Sync>,                  // optional: sessions on all of a person's devices
    ninerouter: Arc<ninerouter::NineRouter>, // optional: AI quota from the owner's own 9router
    placement: Mutex<Placement>,
    glass: Mutex<bool>, // see-through background (tray menu > Transparent); kept in settings.json
    autostart: Option<autostart::Autostart>, // None when the system cannot say where the program is
    autostart_choice: Mutex<autostart::Choice>, // has the owner decided yet (autostart.json)
    started: std::time::Instant, // when the program began, for the speed log
    page_marked: std::sync::atomic::AtomicBool, // the page's start is written to the speed log once
}

fn load_glass(folder: &std::path::Path) -> bool {
    std::fs::read_to_string(folder.join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["transparent"].as_bool())
        .unwrap_or(true)
}

// Where the user dragged the pill: the middle of its top edge, in screen pixels. None = top centre.
struct Placement {
    anchor: Option<(i32, i32)>,
    placed_at: Instant, // when the app last moved the window itself (those moves are not drags)
    docked: bool,       // at the top edge of its screen: drawn as part of the edge, like a notch
}

impl Placement {
    fn load(folder: &std::path::Path) -> Placement {
        let anchor = std::fs::read_to_string(folder.join("window.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| Some((v["x"].as_i64()? as i32, v["y"].as_i64()? as i32)));
        Placement {
            anchor,
            placed_at: Instant::now(),
            docked: false,
        }
    }
}

fn save_anchor(folder: &std::path::Path, anchor: Option<(i32, i32)>) {
    let path = folder.join("window.json");
    match anchor {
        Some((x, y)) => {
            let _ = store::write_atomic(
                &path,
                serde_json::json!({"x": x, "y": y}).to_string().as_bytes(),
            );
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

// Top-left corner for a window of this size: centred under the anchor, kept fully on the screen.
// anchor = middle of the top edge; screen = (x, y, width, height); all in screen pixels.
pub fn window_origin(
    anchor: (i32, i32),
    size: (i32, i32),
    screen: (i32, i32, i32, i32),
) -> (i32, i32) {
    let max_x = (screen.0 + screen.2 - size.0).max(screen.0);
    let max_y = (screen.1 + screen.3 - size.1).max(screen.1);
    (
        (anchor.0 - size.0 / 2).clamp(screen.0, max_x),
        anchor.1.clamp(screen.1, max_y),
    )
}

impl App {
    fn store(&self) -> Store {
        Store::new(&self.folder)
    }
}

// MARK: what the page needs

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CategoryView {
    key: String,
    label: String,
    icon: String,
    color: String,
    built_in: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct State {
    subjects: Vec<Subject>,
    categories: Vec<CategoryView>,
    // sorted, so two answers with the same content are the same text (the page compares them)
    today_minutes: BTreeMap<String, f64>,
    today_done: BTreeSet<String>,
    version: &'static str,
    transparent: bool,
    prayer: prayer::View,
    autostart: AutostartView,
}

// Start with Windows, as the page shows it. `enabled` is read from the system each time.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AutostartView {
    available: bool,
    enabled: bool,
    ask: bool, // show the one-time offer
    label: &'static str,
    when: &'static str, // the end of the question: "Open KaizeNotch when ...?"
}

fn built_in_categories() -> Vec<CategoryView> {
    [
        ("academic", "book", "#3987e5"),
        ("health", "walk", "#199e70"),
        ("soul", "moon", "#c98500"),
        ("personal", "drop", "#d55181"),
    ]
    .iter()
    .map(|(k, icon, color)| CategoryView {
        key: k.to_string(),
        label: store::built_in_label(k).unwrap().to_string(),
        icon: icon.to_string(),
        color: color.to_string(),
        built_in: true,
    })
    .collect()
}

fn state_of(app: &App) -> State {
    let s = app.store();
    let mut categories = built_in_categories();
    categories.extend(s.load_categories().into_iter().map(|c| CategoryView {
        key: c.key,
        label: c.label,
        icon: c.icon,
        color: c.color,
        built_in: false,
    }));
    let (today_minutes, today_done) = s.today();
    State {
        subjects: s.load_subjects().iter().map(Subject::filled).collect(),
        categories,
        today_minutes: today_minutes.into_iter().collect(),
        today_done: today_done.into_iter().collect(),
        version: env!("CARGO_PKG_VERSION"),
        transparent: *app.glass.lock().unwrap(),
        prayer: prayer::view(&app.folder, Local::now()),
        autostart: autostart_view(app),
    }
}

fn autostart_view(app: &App) -> AutostartView {
    let enabled = app.autostart.as_ref().is_some_and(|a| a.is_enabled());
    let asked = app.autostart_choice.lock().unwrap().asked;
    AutostartView {
        available: app.autostart.is_some(),
        enabled,
        ask: app.autostart.is_some() && autostart::should_ask(asked, enabled),
        label: autostart::label(),
        when: autostart::when(),
    }
}

// The owner has decided (a switch, an answer to the offer): the offer is not shown again
fn remember_autostart_answer(app: &App) {
    let mut choice = app.autostart_choice.lock().unwrap();
    if !choice.asked {
        choice.asked = true;
        let _ = choice.save(&app.folder);
    }
}

// Switch it on or off (the page and the tray menu both come here). Off never creates anything.
fn apply_autostart(app: &App, on: bool) -> Result<(), String> {
    let a = app
        .autostart
        .as_ref()
        .ok_or("Not available on this computer")?;
    remember_autostart_answer(app);
    if on {
        a.enable()
    } else {
        a.disable()
    }
}

// After a session or an edit: refresh report.html and (if sharing) the web copy, off the UI thread
fn data_changed(handle: &AppHandle) {
    let app = handle.state::<App>();
    let store = app.store();
    std::thread::spawn(move || {
        let _ = report::write_local(&store);
    });
    if let Some(share) = app.share.clone() {
        if share.is_on() {
            let handle = handle.clone();
            tauri::async_runtime::spawn(async move { upload_with_retry(handle, share).await });
        }
    }
}

async fn upload_with_retry(handle: AppHandle, share: Arc<Share>) {
    if let Some(wait) = share.upload(false).await {
        // too soon after the last upload: one delayed retry, however many changes come in meanwhile
        if share.claim_pending() {
            tokio::time::sleep(wait).await;
            share.release_pending();
            share.upload(false).await;
        }
    }
    refresh_tray(&handle);
}

// Stop Sharing could not reach the service: try again until the page is gone, and tell the panel each time
fn keep_stopping(handle: &AppHandle, share: Arc<Share>) {
    if !share.claim_retry() {
        return;
    }
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(wait) = share.next_try() {
            tokio::time::sleep(wait).await;
            share.finish_stopping().await;
            let _ = handle.emit("share", share_json(&handle.state::<App>()));
            refresh_tray(&handle);
        }
    });
}

// MARK: commands

#[tauri::command]
fn get_state(app: tauri::State<App>) -> State {
    state_of(&app)
}

#[tauri::command]
fn save_subjects(
    handle: AppHandle,
    app: tauri::State<App>,
    subjects: Vec<Subject>,
) -> Result<State, String> {
    let mut seen = HashSet::new();
    let clean: Vec<Subject> = subjects
        .into_iter()
        .filter_map(|mut s| {
            s.name = s
                .name
                .trim()
                .chars()
                .take(store::MAX_SUBJECT_NAME)
                .collect();
            s.minutes = s.minutes.clamp(1.0, 180.0);
            s.break_minutes = s.break_minutes.clamp(0.0, 60.0);
            (!s.name.is_empty() && seen.insert(s.name.to_lowercase())).then_some(s)
        })
        .collect();
    app.store()
        .save_subjects(&clean)
        .map_err(|e| e.to_string())?;
    data_changed(&handle);
    Ok(state_of(&app))
}

#[tauri::command]
fn add_category(handle: AppHandle, app: tauri::State<App>, name: String) -> Result<State, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Type a name first".into());
    }
    if name.chars().count() > store::MAX_CATEGORY_LABEL {
        return Err(format!("Keep it to {} letters", store::MAX_CATEGORY_LABEL));
    }
    let s = app.store();
    let mut custom = s.load_categories();
    let all = state_of(&app).categories;
    if all
        .iter()
        .any(|c| c.label.to_lowercase() == name.to_lowercase())
    {
        return Err(format!("{name} is already a tab"));
    }
    let (color, icon) = store::PALETTE[custom.len() % store::PALETTE.len()];
    let key = store::category_key(&name, &all.iter().map(|c| c.key.clone()).collect());
    custom.push(CustomCategory {
        key,
        label: name,
        icon: icon.into(),
        color: color.into(),
    });
    s.save_categories(&custom).map_err(|e| e.to_string())?;
    data_changed(&handle);
    Ok(state_of(&app))
}

// Only a custom category with no activities left; old sessions keep its key, so past time still counts
#[tauri::command]
fn remove_category(
    handle: AppHandle,
    app: tauri::State<App>,
    key: String,
) -> Result<State, String> {
    let s = app.store();
    if s.load_subjects().iter().any(|x| x.category() == key) {
        return Err("Move or delete its activities first".into());
    }
    let custom: Vec<CustomCategory> = s
        .load_categories()
        .into_iter()
        .filter(|c| c.key != key)
        .collect();
    s.save_categories(&custom).map_err(|e| e.to_string())?;
    data_changed(&handle);
    Ok(state_of(&app))
}

#[tauri::command]
fn log_session(
    handle: AppHandle,
    app: tauri::State<App>,
    session: NewSession,
) -> Result<State, String> {
    app.store()
        .append_session(&session)
        .map_err(|e| e.to_string())?;
    if session.actual_min >= 1.0 || session.completed {
        data_changed(&handle); // quick taps don't change the report enough to upload
    }
    sync_if_due(&handle);
    Ok(state_of(&app))
}

// Prayer times: the place, the method, and whether the reminders are on (kept in prayer.json)
#[tauri::command]
fn save_prayer(app: tauri::State<App>, settings: prayer::Settings) -> Result<State, String> {
    settings
        .checked()?
        .save(&app.folder)
        .map_err(|e| e.to_string())?;
    Ok(state_of(&app))
}

// The switch in the panel
#[tauri::command]
fn set_autostart(handle: AppHandle, app: tauri::State<App>, on: bool) -> Result<State, String> {
    let result = apply_autostart(&app, on);
    refresh_tray(&handle);
    result?;
    Ok(state_of(&app))
}

// "Not now" on the first-run offer: nothing is switched on, and it is not asked again
#[tauri::command]
fn dismiss_autostart_offer(app: tauri::State<App>) -> State {
    remember_autostart_answer(&app);
    state_of(&app)
}

// The size of the pill or the panel (without the room around it). The panel is never taller than the
// screen has room for (small laptops at 150% scaling); the page scrolls inside it then.
fn shape_size(expanded: bool, height: Option<f64>, width: Option<f64>, room: f64) -> (f64, f64) {
    if expanded {
        let tallest = room.clamp(240.0, 640.0);
        (PANEL_WIDTH, height.unwrap_or(320.0).clamp(80.0, tallest))
    } else {
        let w = width.filter(|w| w.is_finite()).unwrap_or(PILL.0);
        (w.clamp(PILL_MIN_WIDTH, PANEL_WIDTH), PILL.1)
    }
}

// The page asks for room for the panel (with its height) or just the pill (with its width). Answers
// with the height the shape may have (a small screen allows less than was asked).
#[tauri::command]
fn set_expanded(
    window: WebviewWindow,
    expanded: bool,
    height: Option<f64>,
    width: Option<f64>,
    glow: Option<bool>,
) -> f64 {
    let room = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| m.size().height as f64 / m.scale_factor() - 60.0)
        .unwrap_or(640.0);
    let shape = shape_size(expanded, height, width, room);
    let below = if expanded {
        BELOW_PANEL
    } else if glow.unwrap_or(false) {
        BELOW_PILL_GLOW
    } else {
        BELOW_PILL
    };
    place(&window, (shape.0 + 2.0 * SIDE, shape.1 + below));
    // opening or closing is a good moment to save where the pill was dragged to
    let app = window.state::<App>();
    let anchor = app.placement.lock().unwrap().anchor;
    if anchor.is_some() {
        save_anchor(&app.folder, anchor);
    }
    shape.1
}

#[tauri::command]
fn is_docked(app: tauri::State<App>) -> bool {
    app.placement.lock().unwrap().docked
}

// The drag is over: settle where it was dropped (near the top edge it docks) and remember the spot
#[tauri::command]
fn drag_done(window: WebviewWindow, app: tauri::State<App>) {
    if let (Ok(size), Ok(scale)) = (window.outer_size(), window.scale_factor()) {
        place(
            &window,
            (size.width as f64 / scale, size.height as f64 / scale),
        );
    }
    let anchor = app.placement.lock().unwrap().anchor;
    if anchor.is_some() {
        save_anchor(&app.folder, anchor);
    }
}

#[tauri::command]
fn focus_window(window: WebviewWindow) {
    let _ = window.set_focus();
}

#[tauri::command]
fn open_report(handle: AppHandle) {
    open_report_now(&handle);
}

// Sharing, for the panel (the tray menu has the same actions)
fn share_json(app: &App) -> serde_json::Value {
    let Some(share) = &app.share else {
        return serde_json::json!({"available": false, "state": "off"});
    };
    let (state, url, updated) = match share.view() {
        View::Off => ("off", None, None),
        View::Working => ("working", None, None),
        View::On { url, last_upload } => (
            "on",
            Some(url),
            last_upload.map(|t| t.with_timezone(&Local).format("%d %b, %H:%M").to_string()),
        ),
        View::Stopping { url } => ("stopping", Some(url), None),
    };
    serde_json::json!({"available": true, "state": state, "url": url, "updated": updated, "error": share.last_error(), "live": share.live(), "sessions": share.sessions()})
}

#[tauri::command]
fn share_info(app: tauri::State<App>) -> serde_json::Value {
    share_json(&app)
}

#[tauri::command]
async fn share_start(handle: AppHandle) -> serde_json::Value {
    let share = handle.state::<App>().share.clone();
    if let Some(share) = share {
        share.start().await;
    }
    refresh_tray(&handle);
    share_json(&handle.state::<App>())
}

#[tauri::command]
async fn share_stop(handle: AppHandle) -> serde_json::Value {
    let share = handle.state::<App>().share.clone();
    if let Some(share) = share {
        share.stop().await;
        keep_stopping(&handle, share);
    }
    refresh_tray(&handle);
    share_json(&handle.state::<App>())
}

// The page tells what is running right now (or that nothing is); it goes to the shared page
#[tauri::command]
async fn share_now(handle: AppHandle, status: serde_json::Value) -> Result<(), String> {
    let (share, account) = {
        let app = handle.state::<App>();
        (app.share.clone(), app.account.clone())
    };
    // the People list gets its own, smaller status (the activity's name only if the owner shows it)
    let listed = match &account {
        Some(account) => account.now(&status).await,
        None => true,
    };
    let shared = match share {
        Some(share) => share.now(status).await,
        None => true,
    };
    // an error tells the page to say it again later
    if listed && shared {
        Ok(())
    } else {
        Err("not delivered".into())
    }
}

// A nudge arrived: a short sound, so it is noticed without looking at the pill. The sender picked which
// (a number; account::NUDGE_SOUND_NAMES). All of them are sounds that come with the system: nothing
// is downloaded and nothing of the sender's is played. 0, or a sound that is missing, is the system's
// own notification sound, which follows the person's sound settings (silent if they are off).
#[cfg(windows)]
fn nudge_sound(sound: i64) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBeep(kind: u32) -> i32;
    }
    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut std::ffi::c_void, flags: u32) -> i32;
    }
    const MB_ICONASTERISK: u32 = 0x40; // the "Asterisk" sound; it plays on its own and returns at once
    const SND_ASYNC: u32 = 0x1; // do not wait for the sound to end
    const SND_NODEFAULT: u32 = 0x2; // no other sound in its place: the fallback below is ours
    const SND_FILENAME: u32 = 0x20000;
    // files every Windows 10 and 11 has in C:\Windows\Media
    let file = match sound {
        1 => "ding.wav",
        2 => "chimes.wav",
        3 => "notify.wav",
        4 => "tada.wav",
        5 => "chord.wav",
        _ => "",
    };
    if !file.is_empty() {
        let root = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let path = std::path::Path::new(&root).join("Media").join(file);
        if path.is_file() {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let flags = SND_FILENAME | SND_ASYNC | SND_NODEFAULT;
            if unsafe { PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), flags) } != 0 {
                return;
            }
        }
    }
    unsafe {
        MessageBeep(MB_ICONASTERISK);
    }
}

#[cfg(target_os = "macos")]
fn nudge_sound(sound: i64) {
    let name = match sound {
        1 => "Ping",
        2 => "Purr",
        3 => "Pop",
        4 => "Hero",
        5 => "Funk",
        _ => "Glass",
    };
    let _ = std::process::Command::new("/usr/bin/afplay")
        .arg(format!("/System/Library/Sounds/{name}.aiff"))
        .spawn();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn nudge_sound(_sound: i64) {}

// Hear a sound before sending it (the picker beside the nudge messages)
#[tauri::command]
fn nudge_sound_try(sound: i64) {
    if (0..account::NUDGE_SOUNDS).contains(&sound) {
        nudge_sound(sound);
    }
}

// MARK: sessions on all of a person's devices (optional)

fn sync_json(app: &App) -> serde_json::Value {
    app.sync.view()
}

// A new session goes out at once; the others' are looked for every few minutes
fn sync_if_due(handle: &AppHandle) {
    let app = handle.state::<App>();
    let signed_in = app
        .account
        .as_ref()
        .is_some_and(|a| a.view()["signedIn"] == true);
    if signed_in && app.sync.is_due(&app.store()) {
        let handle = handle.clone();
        tauri::async_runtime::spawn(async move { sync_now(&handle).await });
    }
}

async fn sync_now(handle: &AppHandle) {
    let (sync, account, folder) = {
        let app = handle.state::<App>();
        (app.sync.clone(), app.account.clone(), app.folder.clone())
    };
    let Some(account) = account else { return };
    let added = sync
        .run(&account, || Box::new(Store::new(&folder)))
        .await
        .unwrap_or(0); // a problem is in its view
    if added > 0 {
        data_changed(handle);
    }
    let _ = handle.emit(
        "sync",
        serde_json::json!({"added": added, "sync": sync.view()}),
    );
}

#[tauri::command]
fn sync_info(app: tauri::State<App>) -> serde_json::Value {
    sync_json(&app)
}

// On: fetches and sends right away. Off: this computer stops; forget: the copy online is deleted too.
#[tauri::command]
async fn sync_set(handle: AppHandle, on: bool, forget: bool) -> Result<serde_json::Value, String> {
    let sync = handle.state::<App>().sync.clone();
    let account = the_account(&handle)?;
    if on {
        sync.switch_on(&account).await;
        sync_now(&handle).await;
    } else {
        sync.switch_off(&account, forget).await?;
    }
    Ok(sync.view())
}

// MARK: account and People (optional)

fn account_json(app: &App) -> serde_json::Value {
    match &app.account {
        Some(a) => a.view(),
        None => serde_json::json!({"available": false, "signedIn": false, "show": false}),
    }
}

fn the_account(handle: &AppHandle) -> Result<Arc<account::Account>, String> {
    handle
        .state::<App>()
        .account
        .clone()
        .ok_or_else(|| "Accounts are not available.".to_string())
}

#[tauri::command]
fn account_info(app: tauri::State<App>) -> serde_json::Value {
    account_json(&app)
}

#[tauri::command]
async fn account_sign_up(
    handle: AppHandle,
    username: String,
    email: String,
    password: String,
) -> Result<(), String> {
    let a = the_account(&handle)?;
    a.sign_up(username.trim(), email.trim(), &password)
        .await
        .map_err(|p| p.text)
}

#[tauri::command]
async fn account_confirm(handle: AppHandle, username: String, code: String) -> Result<(), String> {
    let a = the_account(&handle)?;
    a.confirm(username.trim(), &code).await.map_err(|p| p.text)
}

#[tauri::command]
async fn account_resend(handle: AppHandle, username: String) -> Result<(), String> {
    let a = the_account(&handle)?;
    a.resend(username.trim()).await.map_err(|p| p.text)
}

// {"needsCode": true} when the email was never confirmed; otherwise the account as it now is
#[tauri::command]
async fn account_log_in(
    handle: AppHandle,
    name: String,
    password: String,
) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    match a.log_in(&name, &password).await.map_err(|p| p.text)? {
        account::LogIn::NeedsCode => Ok(serde_json::json!({"needsCode": true})),
        account::LogIn::Done => Ok(a.view()),
    }
}

#[tauri::command]
async fn account_forgot(handle: AppHandle, name: String) -> Result<(), String> {
    let a = the_account(&handle)?;
    a.forgot(&name).await.map_err(|p| p.text)
}

#[tauri::command]
async fn account_reset(
    handle: AppHandle,
    name: String,
    code: String,
    password: String,
) -> Result<(), String> {
    let a = the_account(&handle)?;
    a.reset(&name, &code, &password).await.map_err(|p| p.text)
}

#[tauri::command]
async fn account_log_out(handle: AppHandle, anyway: bool) -> Result<serde_json::Value, String> {
    if let Ok(a) = the_account(&handle) {
        a.log_out(anyway).await.map_err(|p| p.text)?;
    }
    Ok(account_json(&handle.state::<App>()))
}

#[tauri::command]
async fn account_delete(handle: AppHandle) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    let sync = handle.state::<App>().sync.clone();
    sync.delete_account(&a).await.map_err(|p| p.text)?;
    Ok(a.view())
}

// Who sees me in the People list: "private" (nobody), "selected" (the usernames in `allow`) or "anyone"
#[tauri::command]
async fn account_audience(
    handle: AppHandle,
    audience: String,
    allow: Vec<String>,
) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    a.set_audience(&audience, &allow)
        .await
        .map_err(|p| p.text)?;
    Ok(a.view())
}

// A new username (the account still logs in with its email or its first username)
#[tauri::command]
async fn account_rename(handle: AppHandle, username: String) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    a.rename(&username).await.map_err(|p| p.text)?;
    Ok(a.view())
}

// Also show the activity's name in the People list ("Personal · Eat"), or only the category
#[tauri::command]
fn account_detail(handle: AppHandle, on: bool) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    a.set_detail(on);
    Ok(a.view())
}

// The page is drawn for the first time: `ms` is how long the page itself took (its own clock), and
// the time since the program began is taken here. Once per run; only these two fixed names.
#[tauri::command]
fn speed_page_ready(app: tauri::State<App>, ms: f64) {
    if app
        .page_marked
        .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    if ms.is_finite() && (0.0..600_000.0).contains(&ms) {
        speed::record(&app.folder, "page first render", ms as u64, true);
    }
    speed::since(&app.folder, "start to page", app.started, true);
}

#[tauri::command]
async fn people_list(handle: AppHandle) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    a.people().await.map_err(|p| p.text)
}

// A tap on someone in the list: one of the fixed messages, by number, or (to someone who allows it)
// own words and an own sound
#[tauri::command]
async fn people_nudge(
    handle: AppHandle,
    to: String,
    kind: i64,
    sound: i64,
    text: Option<String>,
    voice: Option<bool>,
) -> Result<(), String> {
    let a = the_account(&handle)?;
    a.nudge(
        &to,
        kind,
        sound,
        text.as_deref().unwrap_or(""),
        voice.unwrap_or(false),
    )
    .await
    .map_err(|p| p.text)
}

// This person's own nudge sound: a new one (base64 WAV, made by the page), or none
#[tauri::command]
async fn account_voice(
    handle: AppHandle,
    wav: Option<String>,
) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    a.set_voice(wav.as_deref()).await.map_err(|p| p.text)?;
    Ok(a.view())
}

// May people send this person their own words and sounds?
#[tauri::command]
async fn account_custom(handle: AppHandle, on: bool) -> Result<serde_json::Value, String> {
    let a = the_account(&handle)?;
    a.set_custom(on).await.map_err(|p| p.text)?;
    Ok(a.view())
}

#[tauri::command]
fn people_open(handle: AppHandle, app: tauri::State<App>) {
    if let Some(a) = &app.account {
        let _ = handle.opener().open_url(a.people_page(), None::<&str>);
    }
}

#[tauri::command]
async fn share_set_live(handle: AppHandle, on: bool) -> serde_json::Value {
    let share = handle.state::<App>().share.clone();
    if let Some(share) = share {
        share.set_live(on).await;
    }
    share_json(&handle.state::<App>())
}

// The switch for the session list: the web copy is uploaded again with or without it
#[tauri::command]
async fn share_set_sessions(handle: AppHandle, on: bool) -> serde_json::Value {
    let share = handle.state::<App>().share.clone();
    if let Some(share) = share {
        share.set_sessions(on);
        upload_with_retry(handle.clone(), share).await;
    }
    share_json(&handle.state::<App>())
}

#[tauri::command]
fn share_copy(handle: AppHandle, app: tauri::State<App>) {
    if let Some(url) = app.share.as_ref().and_then(|s| s.link()) {
        let _ = handle.clipboard().write_text(url);
    }
}

#[tauri::command]
fn share_open(handle: AppHandle, app: tauri::State<App>) {
    if let Some(url) = app.share.as_ref().and_then(|s| s.link()) {
        let _ = handle.opener().open_url(url, None::<&str>);
    }
}

// MARK: AI quota from the owner's own 9router (optional)

#[tauri::command]
fn nine_info(app: tauri::State<App>) -> serde_json::Value {
    app.ninerouter.view()
}

#[tauri::command]
async fn nine_connect(
    handle: AppHandle,
    address: String,
    password: String,
) -> Result<serde_json::Value, String> {
    let n = handle.state::<App>().ninerouter.clone();
    n.connect(&address, &password).await?;
    refresh_tray(&handle);
    Ok(n.view())
}

#[tauri::command]
fn nine_disconnect(handle: AppHandle, app: tauri::State<App>) -> serde_json::Value {
    app.ninerouter.disconnect();
    refresh_tray(&handle);
    app.ninerouter.view()
}

// force: the Refresh button. Without it (the tab was opened) only when the numbers are a minute old.
#[tauri::command]
async fn nine_refresh(handle: AppHandle, force: bool) {
    let n = handle.state::<App>().ninerouter.clone();
    if force {
        n.refresh(true).await;
    } else {
        n.refresh_if_old().await;
    }
}

// What the pill shows: "off", "lowest", or one account's id
#[tauri::command]
fn nine_on_pill(app: tauri::State<App>, choice: String) -> serde_json::Value {
    app.ninerouter.set_on_pill(&choice);
    app.ninerouter.view()
}

#[tauri::command]
fn nine_glow(app: tauri::State<App>, on: bool) -> serde_json::Value {
    app.ninerouter.set_glow(on);
    app.ninerouter.view()
}

#[tauri::command]
async fn nine_should_offer(handle: AppHandle) -> bool {
    let n = handle.state::<App>().ninerouter.clone();
    n.should_offer().await
}

#[tauri::command]
fn nine_offer_answered(app: tauri::State<App>) {
    app.ninerouter.offer_answered();
}

#[tauri::command]
fn nine_open(handle: AppHandle, app: tauri::State<App>) {
    if let Some(url) = app.ninerouter.dashboard() {
        let _ = handle.opener().open_url(url, None::<&str>);
    }
}

// The x on the panel: close KaizeNotch completely (the tray's Quit does the same)
#[tauri::command]
fn quit_app(handle: AppHandle) {
    handle.exit(0);
}

// Is a newer KaizeNotch out? Asks GitHub where "latest release" points (no account, no data sent).
const RELEASES: &str = "https://github.com/nickaqmal02/KaizeNotch/releases/latest";

pub fn newer(candidate: &str, current: &str) -> bool {
    let parts = |v: &str| -> Option<Vec<u32>> {
        v.trim_start_matches('v')
            .split('.')
            .map(|p| p.parse().ok())
            .collect()
    };
    match (parts(candidate), parts(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

// The newest released version's number, or None if GitHub could not be asked
async fn released_version() -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent("KaizeNotch")
        .build()
        .ok()?;
    // .../releases/latest redirects to .../releases/tag/v0.1.5
    let response = client.get(RELEASES).send().await.ok()?;
    let tag = response.url().path().rsplit('/').next()?.to_string();
    Some(tag.strip_prefix('v')?.to_string())
}

// The quiet check (at start, and now and then while the app stays open): a newer version, or nothing
#[tauri::command]
async fn latest_version() -> Option<String> {
    let version = released_version().await?;
    newer(&version, env!("CARGO_PKG_VERSION")).then_some(version)
}

// The owner pressed the version at the foot of the panel: a newer version, or None when this is the
// latest. An error when GitHub could not be reached, so the panel can say so instead of "up to date".
#[tauri::command]
async fn check_update() -> Result<Option<String>, String> {
    let version = released_version()
        .await
        .ok_or("Could not check for updates. Check your internet and try again.")?;
    Ok(newer(&version, env!("CARGO_PKG_VERSION")).then_some(version))
}

#[tauri::command]
fn open_update(handle: AppHandle) {
    let _ = handle.opener().open_url(RELEASES, None::<&str>);
}

fn open_report_now(handle: &AppHandle) {
    let app = handle.state::<App>();
    if let Ok(path) = report::write_local(&app.store()) {
        let _ = handle
            .opener()
            .open_path(path.to_string_lossy(), None::<&str>);
    }
}

// MARK: window

// Puts the window under its anchor: where the user dragged it, or the top centre of the screen
// (a few pixels below the edge; below the menu bar on a Mac).
fn place(window: &WebviewWindow, (w, h): (f64, f64)) {
    let app = window.state::<App>();
    let monitors = window.available_monitors().unwrap_or_default();
    let inside = |m: &tauri::Monitor, (x, y): (i32, i32)| {
        let (p, s) = (m.position(), m.size());
        x >= p.x && x < p.x + s.width as i32 && y >= p.y && y < p.y + s.height as i32
    };
    let mut placement = app.placement.lock().unwrap();
    // a saved spot on a screen that is no longer plugged in: back to the top centre
    if placement
        .anchor
        .is_some_and(|a| !monitors.iter().any(|m| inside(m, a)))
    {
        placement.anchor = None;
    }
    let monitor = match placement.anchor {
        Some(a) => monitors.iter().find(|m| inside(m, a)).cloned(),
        None => window
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| window.primary_monitor().ok().flatten()),
    };
    let Some(monitor) = monitor else { return };
    let scale = monitor.scale_factor();
    let (mp, ms) = (monitor.position(), monitor.size());
    // at the very top on Windows (it hangs from the edge); below the menu bar on a Mac
    let top = if cfg!(target_os = "macos") { 34.0 } else { 0.0 };
    // dropped close to the top edge: it snaps onto the edge
    if let Some(a) = placement.anchor.as_mut() {
        if a.1 - mp.y < (14.0 * scale) as i32 {
            a.1 = mp.y;
        }
    }
    let anchor = placement.anchor.unwrap_or((
        mp.x + ms.width as i32 / 2,
        mp.y + (top * scale).round() as i32,
    ));
    let size = ((w * scale).round() as i32, (h * scale).round() as i32);
    let (x, y) = window_origin(
        anchor,
        size,
        (mp.x, mp.y, ms.width as i32, ms.height as i32),
    );
    placement.placed_at = Instant::now();
    let docked = y == mp.y;
    let changed = placement.docked != docked;
    placement.docked = docked;
    drop(placement);
    // growing: move first, then widen; shrinking: narrow first, then move. Either way the shape in
    // the middle never shows a frame at the wrong place.
    let growing = window
        .outer_size()
        .map(|s| size.0 > s.width as i32)
        .unwrap_or(true);
    if growing {
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = window.set_size(LogicalSize::new(w, h));
    } else {
        let _ = window.set_size(LogicalSize::new(w, h));
    }
    let _ = window.set_position(PhysicalPosition::new(x, y));
    if changed {
        let _ = window.emit("docked", docked);
    }
}

// The user dragged the window: remember the middle of its top edge
fn on_moved(window: &tauri::Window, pos: &PhysicalPosition<i32>) {
    let app = window.state::<App>();
    let mut placement = app.placement.lock().unwrap();
    if placement.placed_at.elapsed() < Duration::from_millis(300) {
        return; // the app's own move (opening or closing the panel)
    }
    let Ok(size) = window.outer_size() else {
        return;
    };
    placement.anchor = Some((pos.x + size.width as i32 / 2, pos.y));
    // the page waits for the drag to settle before opening, and bends the shape with the movement
    let _ = window.emit("moved", serde_json::json!({"x": pos.x, "y": pos.y}));
}

// Mouse down on the pill or the grip: the system moves the window with the mouse
#[tauri::command]
fn drag_window(window: WebviewWindow) {
    let _ = window.start_dragging();
}

// Double-click on the grip: back to the top centre
#[tauri::command]
fn reset_position(window: WebviewWindow, app: tauri::State<App>) {
    app.placement.lock().unwrap().anchor = None;
    save_anchor(&app.folder, None);
    if let (Ok(size), Ok(scale)) = (window.outer_size(), window.scale_factor()) {
        place(
            &window,
            (size.width as f64 / scale, size.height as f64 / scale),
        );
    }
}

// The page cannot always see the mouse while the window is not focused, so Rust watches the cursor
// and tells it when it enters or leaves the window, and where in the window it is (in screen pixels
// from the window's top left corner): the page needs that to know the mouse is on the pill's grip,
// where it must not open the panel, so the pill can be dragged while it is closed.
fn watch_hover(window: WebviewWindow) {
    std::thread::spawn(move || {
        let mut inside = false;
        let mut last = (f64::NAN, f64::NAN);
        let mut polls = 0u32;
        loop {
            std::thread::sleep(Duration::from_millis(80));
            polls = polls.wrapping_add(1);
            let (Ok(c), Ok(p), Ok(s)) = (
                window.cursor_position(),
                window.outer_position(),
                window.outer_size(),
            ) else {
                continue;
            };
            let at = (c.x - p.x as f64, c.y - p.y as f64);
            let now = at.0 >= 0.0 && at.0 < s.width as f64 && at.1 >= 0.0 && at.1 < s.height as f64;
            // on a change, while the mouse moves inside, and about once a second anyway: one lost
            // message cannot leave the page believing the mouse is still there
            if now != inside || (now && at != last) || polls % 12 == 0 {
                inside = now;
                last = at;
                let _ = window.emit_to(
                    window.label(),
                    "hover",
                    serde_json::json!({ "inside": inside, "x": at.0, "y": at.1 }),
                );
            }
        }
    });
}

// MARK: tray

fn refresh_tray(handle: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (handle.tray_by_id(TRAY_ID), tray_menu(handle)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn tray_menu(handle: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let app = handle.state::<App>();
    let menu = Menu::new(handle)?;
    let note = |text: &str| MenuItem::new(handle, text, false, None::<&str>);
    let item = |id: &str, text: &str| MenuItem::with_id(handle, id, text, true, None::<&str>);
    menu.append(&note(
        "KaizeNotch: hover the pill at the top of the screen",
    )?)?;
    menu.append(&PredefinedMenuItem::separator(handle)?)?;
    menu.append(&item("report", "Open My Report")?)?;
    if let Some(share) = &app.share {
        menu.append(&PredefinedMenuItem::separator(handle)?)?;
        match share.view() {
            View::Off => menu.append(&item("share_start", "Share My Report on the Web…")?)?,
            View::Working => menu.append(&note("Sharing: working…")?)?,
            View::On { url, last_upload } => {
                menu.append(&note("✓ Sharing is on")?)?;
                menu.append(&note(url.trim_start_matches("https://"))?)?;
                if let Some(t) = last_upload {
                    menu.append(&note(&format!(
                        "Updated {}",
                        t.with_timezone(&Local).format("%d %b, %H:%M")
                    ))?)?;
                }
                menu.append(&item("share_copy", "Copy Link")?)?;
                menu.append(&item("share_open", "Open Link in Browser")?)?;
                menu.append(&item("share_stop", "Stop Sharing")?)?;
            }
            View::Stopping { url } => {
                menu.append(&note("Stopping: the page may still be online")?)?;
                menu.append(&note(url.trim_start_matches("https://"))?)?;
                menu.append(&item("share_stop", "Try Again Now")?)?;
            }
        }
        if let Some(err) = share.last_error() {
            menu.append(&note(&err)?)?;
        }
    }
    menu.append(&PredefinedMenuItem::separator(handle)?)?;
    menu.append(&item(
        "ninerouter",
        if app.ninerouter.connected() {
            "AI Quota (9router)…"
        } else {
            "Connect Your 9router…"
        },
    )?)?;
    if let Some(a) = &app.autostart {
        menu.append(&CheckMenuItem::with_id(
            handle,
            "autostart",
            autostart::label(),
            true,
            a.is_enabled(),
            None::<&str>,
        )?)?;
    }
    menu.append(&CheckMenuItem::with_id(
        handle,
        "glass",
        "Transparent",
        true,
        *app.glass.lock().unwrap(),
        None::<&str>,
    )?)?;
    menu.append(&item("data", "Show Data Folder")?)?;
    menu.append(&item("quit", "Quit KaizeNotch")?)?;
    Ok(menu)
}

fn on_tray_menu(handle: &AppHandle, id: &str) {
    let app = handle.state::<App>();
    let share = app.share.clone();
    match id {
        "report" => open_report_now(handle),
        "share_start" | "share_stop" => {
            if let Some(share) = share {
                let (h, start) = (handle.clone(), id == "share_start");
                tauri::async_runtime::spawn(async move {
                    if start {
                        share.start().await;
                    } else {
                        share.stop().await;
                        keep_stopping(&h, share);
                    }
                    let _ = h.emit("share", share_json(&h.state::<App>()));
                    refresh_tray(&h);
                });
                std::thread::sleep(Duration::from_millis(30));
                refresh_tray(handle); // shows "working…" at once
            }
        }
        "share_copy" => {
            if let Some(url) = share.and_then(|s| s.link()) {
                let _ = handle.clipboard().write_text(url);
            }
        }
        "share_open" => {
            if let Some(url) = share.and_then(|s| s.link()) {
                let _ = handle.opener().open_url(url, None::<&str>);
            }
        }
        "ninerouter" => {
            let _ = handle.emit("ninerouter-open", ()); // the panel opens on its form, or its tab
        }
        "autostart" => {
            let on = !app.autostart.as_ref().is_some_and(|a| a.is_enabled());
            let _ = apply_autostart(&app, on);
            refresh_tray(handle);
            let _ = handle.emit("autostart", ()); // an open panel shows the new state
        }
        "glass" => {
            let on = {
                let mut g = app.glass.lock().unwrap();
                *g = !*g;
                *g
            };
            let _ = store::write_atomic(
                &app.folder.join("settings.json"),
                serde_json::json!({"transparent": on})
                    .to_string()
                    .as_bytes(),
            );
            let _ = handle.emit("glass", on);
            refresh_tray(handle);
        }
        "data" => {
            let _ = handle.opener().reveal_item_in_dir(&app.folder);
        }
        "quit" => {
            // the page saves a running session, then quits; if it does not answer, quit anyway
            let _ = handle.emit("quit-request", ());
            let h = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1500));
                h.exit(0);
            });
        }
        _ => {}
    }
}

// MARK: start

pub fn run() {
    let started = std::time::Instant::now();
    let folder = store::default_folder();
    let share = share::api_url().map(|api| Arc::new(Share::new(api, folder.clone())));
    let account = share::api_url()
        .and_then(|api| account::Account::new(api, folder.clone()))
        .map(Arc::new);
    let ninerouter = Arc::new(ninerouter::NineRouter::new(
        folder.clone(),
        Box::new(ninerouter::CredentialStore),
    ));
    tauri::Builder::default()
        // opened a second time: keep the one that is running and make its pill wave
        .plugin(tauri_plugin_single_instance::init(|handle, _, _| {
            let _ = handle.emit("poke", ());
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(App {
            placement: Mutex::new(Placement::load(&folder)),
            glass: Mutex::new(load_glass(&folder)),
            autostart: autostart::Autostart::new().ok(),
            autostart_choice: Mutex::new(autostart::Choice::load(&folder)),
            started,
            page_marked: std::sync::atomic::AtomicBool::new(false),
            sync: Arc::new(sync::Sync::new(&folder)),
            folder,
            share,
            account,
            ninerouter,
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Moved(pos) = event {
                on_moved(window, pos);
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            save_subjects,
            add_category,
            remove_category,
            log_session,
            set_expanded,
            focus_window,
            open_report,
            share_info,
            share_start,
            share_stop,
            share_copy,
            share_open,
            quit_app,
            drag_window,
            reset_position,
            is_docked,
            drag_done,
            latest_version,
            open_update,
            share_now,
            share_set_live,
            share_set_sessions,
            save_prayer,
            check_update,
            set_autostart,
            dismiss_autostart_offer,
            account_info,
            account_sign_up,
            account_confirm,
            account_resend,
            account_log_in,
            account_forgot,
            account_reset,
            account_log_out,
            account_delete,
            account_audience,
            account_rename,
            account_detail,
            account_voice,
            account_custom,
            sync_info,
            sync_set,
            speed_page_ready,
            people_list,
            people_nudge,
            nudge_sound_try,
            people_open,
            nine_info,
            nine_connect,
            nine_disconnect,
            nine_refresh,
            nine_on_pill,
            nine_glow,
            nine_should_offer,
            nine_offer_answered,
            nine_open
        ])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory); // no Dock icon
            let handle = app.handle().clone();
            // first run: write the starter activities so both the page and the report see them
            let state = app.state::<App>();
            let s = state.store();
            if !s.subjects_path().exists() {
                let _ = s.save_subjects(&s.load_subjects());
            }
            let writing = std::time::Instant::now();
            let wrote = report::write_local(&s).is_ok();
            speed::since(&state.folder, "report write", writing, wrote);
            // Start with Windows: mend an entry that points at a program that moved; and someone who
            // had it on before there was a question is counted as having answered it
            if let Some(a) = &state.autostart {
                a.repair();
                // ...and so is someone the setup program already asked
                if a.is_enabled() || autostart::asked_by_setup() {
                    remember_autostart_answer(&state);
                }
            }

            TrayIconBuilder::with_id(TRAY_ID)
                .icon(app.default_window_icon().cloned().expect("bundle icon"))
                .tooltip("KaizeNotch")
                .menu(&tray_menu(&handle)?)
                .show_menu_on_left_click(true)
                .on_menu_event(|h, e| on_tray_menu(h, e.id().as_ref()))
                .build(app)?;

            let window = app.get_webview_window("notch").expect("notch window");
            place(&window, (PILL.0 + 2.0 * SIDE, PILL.1 + BELOW_PILL));
            speed::since(&state.folder, "start setup", state.started, true);
            window.show()?;
            watch_hover(window);
            speed::watch(state.folder.clone());
            // AI quota: every change goes to the page, which draws the numbers and the glow
            let n = state.ninerouter.clone();
            let (weak, to) = (Arc::downgrade(&n), handle.clone());
            n.on_change(move || {
                if let Some(n) = weak.upgrade() {
                    let _ = to.emit("ninerouter", n.view());
                }
            });
            tauri::async_runtime::spawn(n.keep_fresh());
            // sessions of this person's other devices
            {
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        sync_if_due(&handle);
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                });
            }
            // someone who is shown in the People list can be nudged: look every so often, tell the pill
            if let Some(account) = state.account.clone() {
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(20)).await;
                        if let Some(n) = account.check_nudge().await {
                            // their own sound is played by the page; without one, a system sound here
                            let wav = if n.voice {
                                account.nudge_voice().await
                            } else {
                                None
                            };
                            if wav.is_none() {
                                nudge_sound(n.sound);
                            }
                            let _ = handle.emit(
                                "nudge",
                                serde_json::json!({"from": n.from, "kind": n.kind, "text": n.text, "wav": wav}),
                            );
                        }
                    }
                });
            }
            // Stop Sharing was pressed before the app closed, and the page is not gone yet
            if let Some(share) = state.share.clone().filter(|s| s.is_stopping()) {
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    share.finish_stopping().await;
                    let _ = handle.emit("share", share_json(&handle.state::<App>()));
                    refresh_tray(&handle);
                    keep_stopping(&handle, share);
                });
            }
            // a share that was on when the app last quit: catch up with anything new
            if let Some(share) = state.share.clone().filter(|s| s.is_on()) {
                data_changed(&handle);
                // nothing is running yet: clear a status left behind if the app was closed mid-session
                tauri::async_runtime::spawn(async move {
                    share.now(serde_json::json!({"state": "idle"})).await;
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("KaizeNotch failed to start");
}

// `kaizenotch --report-json [folder] [--shared]` prints the report data and exits (no window)
pub fn report_json_cli(args: &[String]) -> Option<String> {
    if args.get(1).map(String::as_str) != Some("--report-json") {
        return None;
    }
    let folder = args
        .iter()
        .skip(2)
        .find(|a| *a != "--shared")
        .map(PathBuf::from)
        .unwrap_or_else(store::default_folder);
    let shared = args.iter().any(|a| a == "--shared");
    Some(String::from_utf8(report::json_bytes(&Store::new(&folder), shared)).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    // Windows' web view keeps old copies of files it has seen under the same address, so an update
    // would show the previous version's page. Every address carries the version to prevent that.
    #[test]
    fn the_window_stays_under_its_anchor_and_on_the_screen() {
        let screen = (0, 0, 1920, 1080);
        // pill and panel are both centred under the same point
        assert_eq!(super::window_origin((960, 6), (200, 36), screen), (860, 6));
        assert_eq!(super::window_origin((960, 6), (440, 320), screen), (740, 6));
        // dragged to the right edge and the bottom: pushed back inside
        assert_eq!(
            super::window_origin((1900, 1070), (440, 320), screen),
            (1480, 760)
        );
        assert_eq!(super::window_origin((5, 500), (200, 36), screen), (0, 500));
        // a second screen to the left has negative coordinates
        assert_eq!(
            super::window_origin((-960, 6), (200, 36), (-1920, 0, 1920, 1080)),
            (-1060, 6)
        );
    }

    // The page draws the shape at these sizes: ui/app.js and ui/style.css say the same numbers
    #[test]
    fn the_pill_is_as_wide_as_it_asks_and_the_panel_fits_the_screen() {
        let size = super::shape_size;
        assert_eq!(size(false, None, None, 900.0), super::PILL);
        assert_eq!(size(false, None, Some(263.0), 900.0), (263.0, 36.0));
        assert_eq!(size(false, None, Some(9000.0), 900.0), (440.0, 36.0));
        assert_eq!(size(false, None, Some(1.0), 900.0), (120.0, 36.0));
        assert_eq!(size(false, None, Some(f64::NAN), 900.0), super::PILL);
        assert_eq!(size(true, Some(231.0), None, 900.0), (440.0, 231.0));
        assert_eq!(size(true, Some(900.0), None, 900.0), (440.0, 640.0));
        assert_eq!(size(true, Some(900.0), None, 420.0), (440.0, 420.0));
        let js = include_str!("../../ui/app.js");
        assert!(js.contains(&format!("const PANEL_W = {};", super::PANEL_WIDTH)));
        assert!(js.contains(&format!("const PILL_MIN = {};", super::PILL_MIN_WIDTH)));
        let css = include_str!("../../ui/style.css");
        assert!(css.contains(&format!("height: var(--h, {}px)", super::PILL.1)));
    }

    #[test]
    fn only_a_higher_version_counts_as_an_update() {
        assert!(super::newer("0.1.5", "0.1.4"));
        assert!(super::newer("0.2.0", "0.1.9"));
        assert!(super::newer("0.1.10", "0.1.9"));
        assert!(!super::newer("0.1.4", "0.1.4"));
        assert!(!super::newer("0.1.3", "0.1.4"));
        assert!(!super::newer("latest", "0.1.4"));
    }

    #[test]
    fn page_addresses_carry_the_app_version() {
        let v = env!("CARGO_PKG_VERSION");
        let html = include_str!("../../ui/index.html");
        assert!(
            html.contains(&format!("style.css?v={v}")),
            "ui/index.html: style.css?v= is not {v}"
        );
        assert!(
            html.contains(&format!("app.js?v={v}")),
            "ui/index.html: app.js?v= is not {v}"
        );
        let conf = include_str!("../tauri.conf.json");
        assert!(
            conf.contains(&format!("\"version\": \"{v}\"")),
            "tauri.conf.json version is not {v}"
        );
        assert!(
            conf.contains(&format!("index.html?v={v}")),
            "tauri.conf.json window url is not index.html?v={v}"
        );
        let pkg = include_str!("../../package.json");
        assert!(
            pkg.contains(&format!("\"version\": \"{v}\"")),
            "package.json version is not {v}"
        );
    }
}
