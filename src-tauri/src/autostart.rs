// Start with Windows (start at login): open KaizeNotch by itself when the user signs in.
//
// What is written, and where:
//   Windows  a value named "KaizeNotch" under HKEY_CURRENT_USER\Software\Microsoft\Windows\
//            CurrentVersion\Run, holding the quoted path of the program. Per user, no admin needed.
//            (Windows' own Settings > Apps > Startup and Task Manager > Startup list it and can switch
//            it off; that is the StartupApproved\Run key, which auto-launch keeps in step.)
//   Mac      a launch agent in ~/Library/LaunchAgents (the development build only; the real Mac app is
//            a different program). Linux: an autostart .desktop file.
//
// The registry work is done by the `auto-launch` crate. What this file adds is what that crate lacks:
//   - the path is put in quotes (the crate writes it bare, which is ambiguous when it has a space,
//     for example "C:\Program Files\KaizeNotch\kaizenotch.exe" from the MSI)
//   - the entry is made for the current user only, never machine-wide
//   - a stale entry (the program moved) is repaired at start, but an entry is never created from nothing
//   - the one-time question: asked or not is kept in autostart.json in the data folder
// Everything that can be decided without a registry is a plain function with a test below.

use serde::{Deserialize, Serialize};
use std::path::Path;

// The name of the registry value (the same one the first versions of the app used, so people who
// already switched it on from the tray menu stay switched on)
pub const ENTRY_NAME: &str = "KaizeNotch";

// What the control is called, per platform
pub fn label() -> &'static str {
    if cfg!(windows) {
        "Start with Windows"
    } else {
        "Start at login"
    }
}

pub fn when() -> &'static str {
    if cfg!(windows) {
        "Windows starts"
    } else {
        "you log in"
    }
}

// MARK: the question is asked once

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Choice {
    // the owner has decided (answered the offer, or used the switch, or had it on already)
    pub asked: bool,
}

impl Choice {
    pub fn load(folder: &Path) -> Choice {
        std::fs::read_to_string(folder.join("autostart.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        crate::store::write_atomic(
            &folder.join("autostart.json"),
            serde_json::to_string(self)?.as_bytes(),
        )
    }
}

// Offer it only to someone who has not decided yet and does not have it on. Never when it is on:
// people who switched it on in the tray menu before there was a question are not asked.
pub fn should_ask(asked: bool, enabled: bool) -> bool {
    !asked && !enabled
}

// MARK: the entry

// The text stored in the Run key: the full path in quotes, nothing after it
pub fn run_value(exe: &str) -> String {
    format!("\"{exe}\"")
}

// The program named in a Run value. Quoted: what is between the quotes. Not quoted (written by an
// older version): up to the end of ".exe", so a path with spaces is read whole.
pub fn registered_exe(value: &str) -> &str {
    let v = value.trim();
    if let Some(rest) = v.strip_prefix('"') {
        return rest.split('"').next().unwrap_or("");
    }
    match v.to_ascii_lowercase().find(".exe") {
        Some(i) => &v[..i + 4],
        None => v,
    }
}

// Two Windows paths name the same file when they differ only by case, slash direction or the \\?\ prefix
pub fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        p.trim()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

#[derive(Debug, PartialEq)]
pub enum Repair {
    Leave,
    Rewrite,
}

// What to do at start about the entry. `registered` is the Run value if there is one; `exists` says
// whether the program it names is still on the disk.
//   no entry                          leave it (off stays off: nothing is ever created here)
//   names this program, written well  leave it
//   names this program, not quoted    rewrite it (a path with spaces must be in quotes)
//   names a program that is gone      rewrite it (the folder was moved or an old version cleaned up)
//   names another program that exists leave it (a second copy, for example a portable one, must not
//                                     take over the entry of the installed one)
pub fn check_entry(registered: Option<&str>, current_exe: &str, exists: bool) -> Repair {
    let Some(value) = registered else {
        return Repair::Leave;
    };
    if same_path(registered_exe(value), current_exe) {
        if value.trim() == run_value(current_exe) {
            Repair::Leave
        } else {
            Repair::Rewrite
        }
    } else if exists {
        Repair::Leave
    } else {
        Repair::Rewrite
    }
}

// MARK: the system side (thin)

pub struct Autostart {
    inner: auto_launch::AutoLaunch,
    exe: String,
}

impl Autostart {
    pub fn new() -> Result<Autostart, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // on a Mac the real path (a symlink would not survive); on Windows as it is (no \\?\ prefix)
        let exe = if cfg!(windows) {
            exe
        } else {
            exe.canonicalize().unwrap_or(exe)
        };
        let exe = exe.display().to_string();
        let path = if cfg!(windows) {
            run_value(&exe)
        } else {
            exe.clone()
        };
        let mut builder = auto_launch::AutoLaunchBuilder::new();
        builder
            .set_app_name(ENTRY_NAME)
            .set_app_path(&path)
            .set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser)
            .set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent);
        Ok(Autostart {
            inner: builder.build().map_err(|e| e.to_string())?,
            exe,
        })
    }

    // Asked of the system every time; never remembered
    pub fn is_enabled(&self) -> bool {
        self.inner.is_enabled().unwrap_or(false)
    }

    pub fn enable(&self) -> Result<(), String> {
        self.inner.enable().map_err(|e| e.to_string())
    }

    pub fn disable(&self) -> Result<(), String> {
        match self.inner.disable() {
            // nothing to remove is the same as removed
            Err(auto_launch::Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            other => other.map_err(|e| e.to_string())?,
        }
        // an entry for all users (made by an older version run as administrator) cannot be removed
        // without administrator rights: say so instead of showing a switch that springs back
        if self.is_enabled() {
            return Err(
                "Windows still starts it (an entry for all users). Turn it off in Settings > Apps > Startup."
                    .into(),
            );
        }
        Ok(())
    }

    // At start: mend an entry that points at a program that moved, or is not in quotes
    pub fn repair(&self) {
        let registered = read_run_value();
        let exists = registered
            .as_deref()
            .map(|v| Path::new(registered_exe(v)).exists())
            .unwrap_or(false);
        if check_entry(registered.as_deref(), &self.exe, exists) == Repair::Rewrite {
            let _ = self.inner.enable();
        }
    }
}

// The Run value of this user (only this user's: an all-users entry is not ours to rewrite)
#[cfg(windows)]
fn read_run_value() -> Option<String> {
    windows_registry::CURRENT_USER
        .open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run")
        .and_then(|key| key.get_string(ENTRY_NAME))
        .ok()
}

// The setup program (the .exe installer) asks "Open KaizeNotch every time Windows starts?" itself
// and leaves this mark, whatever the answer, so the app does not ask the same thing again
// (src-tauri/windows/hooks.nsh writes it; keep the two in step).
pub const SETUP_KEY: &str = r"Software\KaizeNotch";
pub const SETUP_ASKED: &str = "StartupAsked";

#[cfg(windows)]
pub fn asked_by_setup() -> bool {
    windows_registry::CURRENT_USER
        .open(SETUP_KEY)
        .and_then(|key| key.get_string(SETUP_ASKED))
        .is_ok()
}

#[cfg(not(windows))]
pub fn asked_by_setup() -> bool {
    false
}

// Only Windows keeps its entry in a value that can be read back; elsewhere there is nothing to mend
#[cfg(not(windows))]
fn read_run_value() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Program Files\KaizeNotch\kaizenotch.exe";

    #[test]
    fn nobody_is_asked_twice_or_asked_when_it_is_already_on() {
        assert!(should_ask(false, false)); // new user
        assert!(!should_ask(true, false)); // answered "Not now" before
        assert!(!should_ask(false, true)); // switched on in the tray menu in an earlier version
        assert!(!should_ask(true, true));
    }

    #[test]
    fn the_answer_is_kept_in_a_file_and_a_bad_file_means_not_asked() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!Choice::load(dir.path()).asked); // no file yet
        Choice { asked: true }.save(dir.path()).unwrap();
        assert!(Choice::load(dir.path()).asked);
        assert!(!dir.path().join("autostart.tmp").exists()); // the temp file was renamed away
        std::fs::write(dir.path().join("autostart.json"), "not json {").unwrap();
        assert!(!Choice::load(dir.path()).asked);
        std::fs::write(dir.path().join("autostart.json"), "{}").unwrap();
        assert!(!Choice::load(dir.path()).asked);
    }

    #[test]
    fn the_path_is_quoted_so_spaces_cannot_split_it() {
        assert_eq!(run_value(EXE), format!("\"{EXE}\""));
    }

    #[test]
    fn the_program_is_read_back_from_quoted_and_old_unquoted_values() {
        assert_eq!(registered_exe(&run_value(EXE)), EXE);
        assert_eq!(registered_exe(&format!("\"{EXE}\" ")), EXE); // the crate leaves a space after it
        assert_eq!(registered_exe(&format!("{EXE} ")), EXE); // older version: bare path, trailing space
        assert_eq!(registered_exe(&format!("{EXE} --minimized")), EXE);
        assert_eq!(registered_exe(r"C:\Apps\Kaize.EXE"), r"C:\Apps\Kaize.EXE");
        assert_eq!(registered_exe(""), "");
    }

    #[test]
    fn paths_that_differ_only_by_case_or_slashes_are_the_same_file() {
        assert!(same_path(EXE, &EXE.to_uppercase()));
        assert!(same_path(EXE, &EXE.replace('\\', "/")));
        assert!(same_path(EXE, &format!(r"\\?\{EXE}")));
        assert!(!same_path(EXE, r"C:\Users\me\kaizenotch.exe"));
    }

    #[test]
    fn an_entry_is_mended_only_when_it_is_stale_and_never_made_from_nothing() {
        let good = run_value(EXE);
        // switched off: nothing is created
        assert_eq!(check_entry(None, EXE, false), Repair::Leave);
        // already right (also with the crate's trailing space, and another letter case)
        assert_eq!(check_entry(Some(&good), EXE, true), Repair::Leave);
        assert_eq!(
            check_entry(Some(&format!("{good} ")), EXE, true),
            Repair::Leave
        );
        assert_eq!(
            check_entry(Some(&good.to_uppercase()), EXE, true),
            Repair::Rewrite
        );
        // this program but a bare path from an older version: put it in quotes
        assert_eq!(check_entry(Some(EXE), EXE, true), Repair::Rewrite);
        // the program it names is gone (portable folder moved, old Scoop version cleaned up)
        let old = run_value(r"D:\old\KaizeNotch\kaizenotch.exe");
        assert_eq!(check_entry(Some(&old), EXE, false), Repair::Rewrite);
        // it names another copy that still exists: that copy keeps its entry
        assert_eq!(check_entry(Some(&old), EXE, true), Repair::Leave);
    }
}
