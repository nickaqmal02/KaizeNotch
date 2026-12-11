// Speed log: how long things took, to see whether the app is getting slower or faster.
//
// One JSON line per measurement in speed.jsonl, next to the data:
//   {"t": 1765360000, "v": "0.3.7", "os": "windows", "what": "PUT people/now", "ms": 212, "ok": true}
// and, every five minutes, how much of the computer the app uses (itself and the web view it starts):
//   {"t": 1765360000, "v": "0.3.8", "os": "windows", "what": "use", "mem": 148, "cpu": 0.4}
// "mem" is in MB (added up over its processes, so memory they share counts more than once); "cpu" is
// the average since the line before, in percent of one processor core.
// Only the name of a step and these numbers. Never a username, an activity, an address or a key. The
// file stays on this computer (nothing sends it anywhere); perf/speed.ipynb reads it. It is kept
// small: when it passes MAX_BYTES the older half is dropped.
// Switch it off with KAIZENOTCH_SPEED=0.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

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

pub fn record(folder: &Path, what: &str, ms: u64, ok: bool) {
    let at = chrono::Utc::now().timestamp();
    append(folder, &line(at, what, ms, ok));
}

pub fn use_line(at: i64, mem_mb: u64, cpu: f32) -> String {
    let cpu = (f64::from(cpu) * 10.0).round() / 10.0;
    serde_json::json!({"t": at, "v": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS,
                       "what": "use", "mem": mem_mb, "cpu": cpu})
    .to_string()
}

// `me` and everything it started, and what those started, from (process, its parent) pairs
pub fn family(me: u32, pairs: &[(u32, Option<u32>)]) -> Vec<u32> {
    let mut all = vec![me];
    let mut next = 0;
    while next < all.len() {
        let parent = all[next];
        for (pid, of) in pairs {
            if *of == Some(parent) && !all.contains(pid) {
                all.push(*pid);
            }
        }
        next += 1;
    }
    all
}

const WATCH_EVERY: Duration = Duration::from_secs(300);

// Adds up memory and processor time of `me` and everything it started. The processor time is each
// process's own running total, compared with the last look (sysinfo's ready-made percentage is wrong
// for the first stretch on Windows).
struct Meter {
    system: System,
    me: Pid,
    last: HashMap<u32, u64>, // process -> processor time so far, in milliseconds
    at: Instant,
}

impl Meter {
    fn new(me: Pid) -> Meter {
        let mut meter = Meter {
            system: System::new(),
            me,
            last: HashMap::new(),
            at: Instant::now(),
        };
        meter.sample(); // where the first stretch is measured from
        meter
    }

    // Memory in MB now, and processor use since the last call in percent of one core
    fn sample(&mut self) -> (u64, f32) {
        let what = ProcessRefreshKind::nothing().with_memory().with_cpu();
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, what);
        let pairs: Vec<_> = self
            .system
            .processes()
            .iter()
            .filter(|(_, p)| p.thread_kind().is_none()) // Linux lists threads too
            .map(|(pid, p)| (pid.as_u32(), p.parent().map(|x| x.as_u32())))
            .collect();
        let (mut bytes, mut busy, mut now) = (0, 0, HashMap::new());
        for pid in family(self.me.as_u32(), &pairs) {
            if let Some(p) = self.system.process(Pid::from_u32(pid)) {
                let time = p.accumulated_cpu_time();
                bytes += p.memory();
                busy += time.saturating_sub(self.last.get(&pid).copied().unwrap_or(0));
                now.insert(pid, time);
            }
        }
        let wall = self.at.elapsed().as_secs_f32() * 1000.0;
        self.last = now;
        self.at = Instant::now();
        (bytes / 1_048_576, busy as f32 / wall.max(1.0) * 100.0)
    }
}

// Notes the app's memory and processor use every five minutes, in a thread of its own
pub fn watch(folder: PathBuf) {
    if off() {
        return;
    }
    let Ok(me) = sysinfo::get_current_pid() else {
        return;
    };
    std::thread::spawn(move || {
        let mut meter = Meter::new(me);
        loop {
            std::thread::sleep(WATCH_EVERY);
            let (mem, cpu) = meter.sample();
            append(&folder, &use_line(chrono::Utc::now().timestamp(), mem, cpu));
        }
    });
}

// A problem writing the log is never a problem for the app: it is skipped
fn append(folder: &Path, line: &str) {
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
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{line}");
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
    fn the_use_is_added_up_over_the_app_and_what_it_started() {
        let pairs = [
            (1, None),
            (10, Some(1)),
            (11, Some(10)),
            (12, Some(11)),
            (20, Some(1)),
            (10, Some(12)),
        ];
        let mut f = family(10, &pairs);
        f.sort();
        assert_eq!(f, [10, 11, 12]); // not 20 (a neighbour), and a loop in the list ends
        let v: serde_json::Value = serde_json::from_str(&use_line(5, 148, 0.449)).unwrap();
        assert_eq!(
            (v["mem"].as_u64(), v["cpu"].as_f64()),
            (Some(148), Some(0.4))
        );
    }

    #[test]
    fn the_system_says_how_much_this_program_uses() {
        let mut meter = Meter::new(sysinfo::get_current_pid().unwrap());
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {} // be busy, so there is something to see
        let (mem, cpu) = meter.sample();
        assert!(mem > 0 && mem < 10_000, "{mem} MB");
        assert!(cpu > 5.0 && cpu < 5000.0, "{cpu} %");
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
