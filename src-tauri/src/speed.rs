// Speed log: how long things took, to see whether the app is getting slower or faster.
//
// One JSON line per measurement in speed.jsonl, next to the data:
//   {"t": 1765360000, "v": "0.3.7", "os": "windows", "what": "PUT people/now", "ms": 212, "ok": true}
// Only the name of a step and milliseconds. Never a username, an activity, an address or a key. The
// file stays on this computer (nothing sends it anywhere); perf/speed.ipynb reads it. It is kept
// small: when it passes MAX_BYTES the older half is dropped.
// Switch it off with KAIZENOTCH_SPEED=0.

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

pub const FILE: &str = "speed.jsonl";
const MAX_BYTES: u64 = 512 * 1024;
const WHAT_MAX: usize = 48;

static WRITING: Mutex<()> = Mutex::new(());

// A step's name as it is written: letters, digits, space and / _ . - only, and short. Anything
// else in it (it never should be) is cut out, so nothing private can get in by accident.
pub fn plain_name(what: &str) -> String {
    what.chars()
        .filter(|c| c.is_ascii_alphanumeric() || " /_.-".contains(*c))
        .take(WHAT_MAX)
        .collect()
}

pub fn line(at: i64, what: &str, ms: u64, ok: bool) -> String {
    serde_json::json!({"t": at, "v": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS,
                       "what": plain_name(what), "ms": ms, "ok": ok})
    .to_string()
}

// The newer half of the log, cut at a line
pub fn newer_half(text: &str) -> &str {
    let mut middle = text.len() / 2;
    while !text.is_char_boundary(middle) {
        middle += 1;
    }
    match text[middle..].find('\n') {
        Some(i) => &text[middle + i + 1..],
        None => "",
    }
}

fn off() -> bool {
    std::env::var("KAIZENOTCH_SPEED").is_ok_and(|v| v == "0")
}

// A problem writing the log is never a problem for the app: it is skipped
pub fn record(folder: &Path, what: &str, ms: u64, ok: bool) {
    if off() {
        return;
    }
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let path = folder.join(FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let _ = crate::store::write_atomic(&path, newer_half(&text).as_bytes());
        }
    }
    let at = chrono::Utc::now().timestamp();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{}", line(at, what, ms, ok));
    }
}

pub fn since(folder: &Path, what: &str, started: Instant, ok: bool) {
    record(folder, what, started.elapsed().as_millis() as u64, ok);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_holds_a_step_and_a_time_and_nothing_else() {
        let v: serde_json::Value =
            serde_json::from_str(&line(1765360000, "PUT people/now", 212, true)).unwrap();
        assert_eq!(v["what"], "PUT people/now");
        assert_eq!(v["ms"], 212);
        assert_eq!(v["ok"], true);
        assert_eq!(v["v"], env!("CARGO_PKG_VERSION"));
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["ms", "ok", "os", "t", "v", "what"]);
    }

    #[test]
    fn a_name_is_kept_plain_and_short() {
        assert_eq!(
            plain_name("GET people?user=nik@mail.com\n<b>"),
            "GET peopleusernikmail.comb"
        );
        assert_eq!(plain_name(&"x".repeat(200)).len(), WHAT_MAX);
    }

    #[test]
    fn the_log_is_appended_and_the_older_half_goes_when_it_is_big() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), "start setup", 40, true);
        record(dir.path(), "GET people", 180, false);
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text
            .lines()
            .all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok()));

        let many: String = (0..10).map(|i| format!("{{\"n\":{i}}}\n")).collect();
        let kept = newer_half(&many);
        assert!(kept.starts_with("{\"n\":"));
        assert!(kept.ends_with("{\"n\":9}\n"));
        assert!(kept.len() <= many.len() / 2);
        assert_eq!(newer_half("no line end"), "");
    }
}
