// The data files, in the same format as StudyNotch on the Mac, so a folder can move between the two:
//   subjects.json        the activities (name, minutes, break, category, choices, habit or not)
//   categories.json      the user's own categories (key, label, icon, colour)
//   study_sessions.csv   one row per session: the single source of truth for the report
// Windows: %APPDATA%\KaizeNotch\   macOS: ~/Library/Application Support/KaizeNotch/

use chrono::{DateTime, Local, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const CSV_HEADER: &str =
    "id,subject,planned_min,actual_min,started_at,ended_at,completed,category,detail\n";
const OLD_HEADERS: [&str; 2] = [
    "id,subject,planned_min,actual_min,started_at,ended_at,completed",
    "id,subject,planned_min,actual_min,started_at,ended_at,completed,category",
];
// One writer at a time: a session that ends while synced ones are being added
static WRITING: Mutex<()> = Mutex::new(());
pub const BUILT_IN: [&str; 4] = ["academic", "health", "soul", "personal"];
pub const MAX_CATEGORY_LABEL: usize = 16;
pub const MAX_SUBJECT_NAME: usize = 24;

// Colours and icons handed out in turn to new categories (same order as the Mac app)
pub const PALETTE: [(&str, &str); 6] = [
    ("#8e6be8", "star"),
    ("#e8743b", "flame"),
    ("#2aa8c4", "leaf"),
    ("#e0574f", "heart"),
    ("#7fae2e", "bolt"),
    ("#5b6ee1", "music"),
];

pub fn default_folder() -> PathBuf {
    if let Ok(f) = std::env::var("KAIZENOTCH_DATA") {
        return PathBuf::from(f);
    }
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("KaizeNotch")
}

// MARK: activities

fn five() -> f64 {
    5.0
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    pub name: String,
    pub minutes: f64,
    #[serde(default = "five")]
    pub break_minutes: f64,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub options: Option<Vec<String>>,
    #[serde(default)]
    pub needs_all: Option<bool>,
    #[serde(default)]
    pub is_habit: Option<bool>,
}

impl Subject {
    pub fn new(name: &str, minutes: f64, category: &str) -> Subject {
        Subject {
            name: name.to_string(),
            minutes,
            break_minutes: 5.0,
            category: Some(category.to_string()),
            options: Some(default_options(name)),
            needs_all: Some(default_needs_all(name)),
            is_habit: Some(category != "academic"),
        }
    }
    // Older files leave fields out; these are the Mac app's defaults
    pub fn category(&self) -> &str {
        self.category.as_deref().unwrap_or("academic")
    }
    pub fn options(&self) -> Vec<String> {
        self.options
            .clone()
            .unwrap_or_else(|| default_options(&self.name))
    }
    pub fn needs_all(&self) -> bool {
        self.needs_all
            .unwrap_or_else(|| default_needs_all(&self.name))
    }
    pub fn is_habit(&self) -> bool {
        self.is_habit.unwrap_or(self.category() != "academic")
    }

    // Every field written out, so the file reads the same in either app
    pub fn filled(&self) -> Subject {
        Subject {
            name: self.name.clone(),
            minutes: self.minutes,
            break_minutes: self.break_minutes,
            category: Some(self.category().to_string()),
            options: Some(self.options()),
            needs_all: Some(self.needs_all()),
            is_habit: Some(self.is_habit()),
        }
    }
}

// Pray / Solat: the five daily prayers, all needed. Sunnah: common sunnah prayers, any one counts.
pub fn default_options(name: &str) -> Vec<String> {
    let list: &[&str] = match name.to_lowercase().as_str() {
        "pray" | "solat" | "prayer" => &["Subuh", "Zohor", "Asar", "Maghrib", "Isyak"],
        "sunnah" | "sunat" | "solat sunat" | "sunnah prayer" | "nawafil" => {
            &["Dhuha", "Rawatib", "Tahajjud", "Witir", "Hajat"]
        }
        _ => &[],
    };
    list.iter().map(|s| s.to_string()).collect()
}

pub fn default_needs_all(name: &str) -> bool {
    !["sunnah", "sunat", "solat sunat", "sunnah prayer", "nawafil"]
        .contains(&name.to_lowercase().as_str())
}

// MARK: categories

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CustomCategory {
    pub key: String,
    pub label: String,
    pub icon: String,
    pub color: String,
}

// "Quran Club" -> "c-quran-club"; the "c-" prefix can never clash with a built-in key
pub fn category_key(label: &str, taken: &HashSet<String>) -> String {
    let slug: String = label
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = format!("c-{}", if slug.is_empty() { "category" } else { &slug });
    let (mut key, mut n) = (base.clone(), 2);
    while taken.contains(&key) {
        key = format!("{base}-{n}");
        n += 1;
    }
    key
}

pub fn built_in_label(key: &str) -> Option<&'static str> {
    match key {
        "academic" => Some("Academic"),
        "health" => Some("Health"),
        "soul" => Some("Soul"),
        "personal" => Some("Personal"),
        _ => None,
    }
}

// MARK: sessions

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSession {
    pub subject: String,
    pub category: String,
    pub detail: Option<String>,
    pub planned_min: f64,
    pub actual_min: f64,
    pub started_at: DateTime<Local>,
    pub ended_at: DateTime<Local>,
    pub completed: bool,
}

pub struct Store {
    pub folder: PathBuf,
}

impl Store {
    pub fn new(folder: &Path) -> Store {
        let _ = fs::create_dir_all(folder);
        Store {
            folder: folder.to_path_buf(),
        }
    }

    pub fn subjects_path(&self) -> PathBuf {
        self.folder.join("subjects.json")
    }
    pub fn sessions_path(&self) -> PathBuf {
        self.folder.join("study_sessions.csv")
    }
    pub fn categories_path(&self) -> PathBuf {
        self.folder.join("categories.json")
    }

    pub fn load_subjects(&self) -> Vec<Subject> {
        let Ok(text) = fs::read_to_string(self.subjects_path()) else {
            // first run: one of each kind, so every tab shows what it is for
            return vec![
                Subject::new("Study", 25.0, "academic"),
                Subject::new("Walk", 20.0, "health"),
                Subject::new("Read", 15.0, "personal"),
            ];
        };
        if let Ok(list) = serde_json::from_str::<Vec<Subject>>(&text) {
            return list;
        }
        // older file: just names, each 25 minutes of study
        if let Ok(names) = serde_json::from_str::<Vec<String>>(&text) {
            return names
                .iter()
                .map(|n| Subject::new(n, 25.0, "academic"))
                .collect();
        }
        vec![]
    }

    pub fn save_subjects(&self, list: &[Subject]) -> std::io::Result<()> {
        let filled: Vec<Subject> = list.iter().map(Subject::filled).collect();
        write_atomic(
            &self.subjects_path(),
            serde_json::to_string_pretty(&filled)?.as_bytes(),
        )
    }

    pub fn load_categories(&self) -> Vec<CustomCategory> {
        fs::read_to_string(self.categories_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save_categories(&self, list: &[CustomCategory]) -> std::io::Result<()> {
        write_atomic(
            &self.categories_path(),
            serde_json::to_string_pretty(list)?.as_bytes(),
        )
    }

    // Quotes around text fields so a comma in a name cannot break the columns
    pub fn append_session(&self, s: &NewSession) -> std::io::Result<()> {
        let quote = |t: &str| format!("\"{}\"", t.replace('"', "\"\""));
        let row = [
            uuid::Uuid::new_v4().to_string().to_uppercase(),
            quote(&s.subject),
            format!("{:.1}", s.planned_min),
            format!("{:.1}", s.actual_min),
            s.started_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            s.ended_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            if s.completed { "1".into() } else { "0".into() },
            s.category.clone(),
            s.detail.as_deref().map(quote).unwrap_or_default(),
        ]
        .join(",")
            + "\n";
        let path = self.sessions_path();
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let new = !path.exists();
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        if new {
            f.write_all(CSV_HEADER.as_bytes())?;
        }
        f.write_all(row.as_bytes())
    }

    pub fn read_rows(&self) -> Vec<HashMap<String, String>> {
        rows_of(&self.sessions_text().unwrap_or_default())
    }

    // MARK: sync (sync.rs)

    // Every session as the service takes it
    pub fn rows_to_send(&self) -> std::io::Result<Vec<serde_json::Value>> {
        let subjects = self.load_subjects();
        let number = |r: &HashMap<String, String>, k: &str| r.get(k)?.parse::<f64>().ok();
        let file = self.sessions_text()?;
        let columns = columns_of(&file);
        if !columns.is_empty() && columns != CSV_HEADER.trim() && !OLD_HEADERS.contains(&columns) {
            return Err(odd_file("has other columns than KaizeNotch writes"));
        }
        let rows = rows_of(&file);
        let ready = rows
            .iter()
            .filter_map(|r| {
                let text = |k: &str| r.get(k).map(String::as_str).unwrap_or("");
                parse_time(text("started_at")).and(parse_time(text("ended_at")))?;
                // (a row from before categories has the one of its activity, as in the report)
                let mut category = text("category").trim();
                if category.is_empty() {
                    let its = subjects.iter().find(|s| s.name == text("subject"));
                    category = its.map_or("academic", |s| s.category());
                }
                Some(serde_json::json!({
                    "id": text("id").to_uppercase(), "subject": text("subject"), "detail": text("detail"),
                    "category": category,
                    "planned": number(r, "planned_min")?, "actual": number(r, "actual_min")?,
                    "started": text("started_at"), "ended": text("ended_at"),
                    "done": text("completed") == "1",
                }))
            })
            .collect();
        Ok(ready)
    }

    // The session file as text, "" if there is none yet. A file that is there and cannot be read is an error:
    // taking it for an empty one would add every session again.
    fn sessions_text(&self) -> std::io::Result<String> {
        match fs::read_to_string(self.sessions_path()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(odd_file(&format!("cannot be read ({e})"))),
            read => read,
        }
    }

    // Adds the sessions of other devices that are not here yet, all of them or none; the rows that are there
    // stay as they are. The first time, a copy of the file as it was is kept beside it.
    pub fn add_rows(&self, rows: &[serde_json::Value]) -> std::io::Result<usize> {
        if rows.is_empty() {
            return Ok(0);
        }
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let before = self.sessions_text()?;
        let mut have: HashSet<String> = rows_of(&before)
            .iter()
            .filter_map(|r| r.get("id").map(|id| id.to_uppercase()))
            .collect();
        let lines: Vec<String> = rows
            .iter()
            .filter_map(csv_row)
            .filter(|(id, _)| have.insert(id.clone()))
            .map(|(_, line)| line)
            .collect();
        if lines.is_empty() {
            return Ok(0);
        }
        let path = self.sessions_path();
        let copy = self.folder.join("study_sessions.before-sync.csv");
        if !before.is_empty() && !copy.exists() {
            write_atomic(&copy, before.as_bytes())?;
        }
        let gap = if before.is_empty() || before.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let first = before.lines().next().unwrap_or("");
        let columns = columns_of(&before);
        if columns != CSV_HEADER.trim() {
            // no file yet, or one from before categories or choices: a full first line. (A row that is short
            // of the last columns reads as before.)
            if !columns.is_empty() && !OLD_HEADERS.contains(&columns) {
                return Err(odd_file("has other columns than KaizeNotch writes"));
            }
            let rest = before[first.len()..].trim_start_matches(['\r', '\n']);
            let text = format!("{CSV_HEADER}{rest}{gap}{}", lines.concat());
            write_atomic(&path, text.as_bytes())?;
            return Ok(lines.len());
        }
        // (opened to write, not to append: Windows does not let an appending file be cut short again)
        let mut f = fs::OpenOptions::new().write(true).open(&path)?;
        let end = f.seek(SeekFrom::End(0))?;
        let text = format!("{gap}{}", lines.concat());
        if let Err(e) = f.write_all(text.as_bytes()).and_then(|_| f.sync_all()) {
            let _ = f.set_len(end); // no half row
            return Err(e);
        }
        Ok(lines.len())
    }

    // Minutes today per activity, and "name|choice" for each choice finished today (Pray|Subuh)
    pub fn today(&self) -> (HashMap<String, f64>, HashSet<String>) {
        let today = Local::now().date_naive();
        let (mut mins, mut done) = (HashMap::new(), HashSet::new());
        for r in self.read_rows() {
            let (Some(subject), Some(started)) = (
                r.get("subject"),
                r.get("started_at").and_then(|s| parse_time(s)),
            ) else {
                continue;
            };
            if started.date_naive() != today {
                continue;
            }
            if let Some(m) = r.get("actual_min").and_then(|m| m.parse::<f64>().ok()) {
                *mins.entry(subject.clone()).or_insert(0.0) += m;
            }
            let detail = r.get("detail").map(|d| d.trim()).unwrap_or("");
            if !detail.is_empty() && r.get("completed").map(String::as_str) == Some("1") {
                done.insert(format!("{subject}|{detail}"));
            }
        }
        (mins, done)
    }
}

// A session from the service as a line of the file, with its id; None if anything in it is not as it should be
fn csv_row(r: &serde_json::Value) -> Option<(String, String)> {
    let plain = |k: &str| r[k].as_str().filter(|t| !t.chars().any(char::is_control));
    let id = plain("id").filter(|id| uuid::Uuid::parse_str(id).is_ok())?;
    let subject = plain("subject").filter(|t| !t.is_empty())?;
    let detail = plain("detail")?;
    let category = plain("category").filter(|c| !c.is_empty() && !c.contains([',', '"', ' ']))?;
    let (started, ended) = (plain("started")?, plain("ended")?);
    parse_time(started).and(parse_time(ended))?;
    let minutes = |k: &str| r[k].as_f64().filter(|m| (0.0..=1440.0).contains(m));
    let quote = |t: &str| format!("\"{}\"", t.replace('"', "\"\""));
    let id = id.to_uppercase();
    let line = format!(
        "{id},{},{:.1},{:.1},{started},{ended},{},{category},{}\n",
        quote(subject),
        minutes("planned")?,
        minutes("actual")?,
        if r["done"].as_bool()? { 1 } else { 0 },
        if detail.is_empty() {
            String::new()
        } else {
            quote(detail)
        },
    );
    Some((id, line))
}

// Project is built in on the Mac. Here it is only known from the sessions that a Mac synced.
pub fn project() -> CustomCategory {
    CustomCategory {
        key: "c-project".into(),
        label: "Project".into(),
        icon: "star".into(),
        color: "#8e6be8".into(),
    }
}

fn columns_of(file: &str) -> &str {
    let first = file.lines().next().unwrap_or("");
    first.trim_start_matches('\u{feff}').trim()
}

fn odd_file(what: &str) -> std::io::Error {
    std::io::Error::other(format!("study_sessions.csv {what}"))
}

// Rows as column-name -> value maps (header-driven, so older files with fewer columns still read)
fn rows_of(text: &str) -> Vec<HashMap<String, String>> {
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return vec![];
    };
    let names = parse_csv_line(header.trim_start_matches('\u{feff}'));
    lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| names.iter().cloned().zip(parse_csv_line(l)).collect())
        .collect()
}

pub fn parse_time(s: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|t| t.with_timezone(&Local))
}

pub fn parse_csv_line(line: &str) -> Vec<String> {
    let (mut out, mut field, mut quoted) = (vec![], String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' && chars.peek() == Some(&'"') {
                field.push('"');
                chars.next();
            } else if c == '"' {
                quoted = false;
            } else {
                field.push(c);
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            out.push(std::mem::take(&mut field));
        } else if c != '\r' {
            field.push(c);
        }
    }
    out.push(field);
    out
}

// Write to a temp file then rename, so a crash never leaves half a file
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        (dir, store)
    }

    #[test]
    fn csv_quotes_and_commas_round_trip() {
        assert_eq!(
            parse_csv_line(r#"1,"Read, write","say ""hi""",,x"#),
            vec!["1", "Read, write", "say \"hi\"", "", "x"]
        );
    }

    #[test]
    fn old_subject_files_get_the_mac_defaults() {
        let (_d, store) = temp();
        fs::write(
            store.subjects_path(),
            r#"[{"name":"Pray","minutes":5,"category":"soul"},{"name":"SQL","minutes":25}]"#,
        )
        .unwrap();
        let list = store.load_subjects();
        assert_eq!(list[0].options().len(), 5);
        assert!(list[0].is_habit());
        assert_eq!(list[1].category(), "academic");
        assert!(!list[1].is_habit());
        assert_eq!(list[1].break_minutes, 5.0);
        // names-only file from the first version
        fs::write(store.subjects_path(), r#"["Swift","SQL"]"#).unwrap();
        assert_eq!(store.load_subjects().len(), 2);
    }

    #[test]
    fn sessions_append_and_count_today() {
        let (_d, store) = temp();
        let now = Local::now();
        for detail in [Some("Subuh"), Some("Zohor"), None] {
            store
                .append_session(&NewSession {
                    subject: if detail.is_some() {
                        "Pray".into()
                    } else {
                        "SQL, part 2".into()
                    },
                    category: if detail.is_some() {
                        "soul".into()
                    } else {
                        "academic".into()
                    },
                    detail: detail.map(String::from),
                    planned_min: 5.0,
                    actual_min: 5.0,
                    started_at: now - chrono::Duration::minutes(5),
                    ended_at: now,
                    completed: true,
                })
                .unwrap();
        }
        let text = fs::read_to_string(store.sessions_path()).unwrap();
        assert!(text.starts_with(CSV_HEADER));
        let (mins, done) = store.today();
        assert_eq!(mins["Pray"], 10.0);
        assert_eq!(mins["SQL, part 2"], 5.0);
        assert!(done.contains("Pray|Subuh") && done.contains("Pray|Zohor"));
    }

    #[test]
    fn category_keys_are_slugs_and_unique() {
        let taken: HashSet<String> = ["c-quran-club".to_string()].into();
        assert_eq!(category_key("Quran Club", &HashSet::new()), "c-quran-club");
        assert_eq!(category_key("Quran  Club!", &taken), "c-quran-club-2");
        assert_eq!(category_key("!!!", &HashSet::new()), "c-category");
    }

    #[test]
    fn sessions_go_out_and_come_back_the_same() {
        let (_a, here) = temp();
        let (_b, there) = temp();
        let text = "id,subject,planned_min,actual_min,started_at,ended_at,completed,category,detail\n\
            A0000000-0000-4000-8000-000000000001,\"Pray, \"\"early\"\"\",5.0,5.0,2026-12-01T05:58:00+08:00,2026-12-01T06:03:00+08:00,1,soul,\"Subuh\"\n\
            A0000000-0000-4000-8000-000000000002,\"SQL\",25.0,12.3,2026-12-01T09:00:00Z,2026-12-01T09:12:18Z,0,c-project,\n";
        fs::write(here.sessions_path(), text).unwrap();
        assert_eq!(there.add_rows(&here.rows_to_send().unwrap()).unwrap(), 2);
        assert_eq!(fs::read_to_string(there.sessions_path()).unwrap(), text);
        assert_eq!(there.add_rows(&here.rows_to_send().unwrap()).unwrap(), 0); // never twice
        assert!(!there.folder.join("study_sessions.before-sync.csv").exists()); // there was nothing to copy
    }

    #[test]
    fn adding_sessions_leaves_the_file_as_it_was() {
        let (_d, s) = temp();
        // no line break at the end
        let old = format!("{}A0000000-0000-4000-8000-000000000001,\"SQL\",25.0,25.0,2026-12-01T09:00:00Z,2026-12-01T09:25:00Z,1,academic,", CSV_HEADER);
        fs::write(s.sessions_path(), &old).unwrap();
        let good = serde_json::json!({"id": "a0000000-0000-4000-8000-000000000003", "subject": "Walk", "detail": "", "category": "health",
            "planned": 20, "actual": 20, "started": "2026-12-02T09:00:00Z", "ended": "2026-12-02T09:20:00Z", "done": true});
        let mut bad = vec![good.clone(); 5];
        bad[0]["id"] = "x".into();
        bad[1]["subject"] = "a\nb".into();
        bad[2]["category"] = "a,b".into();
        bad[3]["started"] = "soon".into();
        bad[4]["actual"] = "20".into();
        assert_eq!(s.add_rows(&bad).unwrap(), 0);
        assert_eq!(fs::read_to_string(s.sessions_path()).unwrap(), old);
        assert_eq!(s.add_rows(&[good]).unwrap(), 1);
        assert!(fs::read_to_string(s.sessions_path())
            .unwrap()
            .starts_with(&format!("{old}\n")));
        assert_eq!(s.read_rows()[1]["subject"], "Walk");
        let copy = fs::read_to_string(s.folder.join("study_sessions.before-sync.csv")).unwrap();
        assert_eq!(copy, old);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_alone() {
        let (_a, s) = temp();
        let (_b, other) = temp();
        let row = "A0000000-0000-4000-8000-000000000001,\"SQL\",25.0,25.0,2026-12-01T09:00:00Z,2026-12-01T09:25:00Z,1,academic,\n";
        fs::write(other.sessions_path(), format!("{CSV_HEADER}{row}")).unwrap();
        let rows = other.rows_to_send().unwrap();
        // saved by another program: "Café" in Windows' own letters; and columns in another order
        let mut ansi = format!("{CSV_HEADER}{row}").into_bytes();
        ansi.extend(b"x,\"Caf\xe9\"\n");
        for odd in [ansi, b"subject,id\nSQL,1\n".to_vec()] {
            fs::write(s.sessions_path(), &odd).unwrap();
            assert!(s.add_rows(&rows).is_err() && s.rows_to_send().is_err());
            assert_eq!(fs::read(s.sessions_path()).unwrap(), odd);
        }
    }

    #[test]
    fn a_file_from_before_categories_gets_the_new_columns() {
        for old in OLD_HEADERS {
            let (_a, s) = temp();
            let (_b, other) = temp();
            let row = "A0000000-0000-4000-8000-00000000000";
            let when = "25.0,25.0,2026-12-01T09:00:00Z,2026-12-01T09:25:00Z,1";
            fs::write(s.sessions_path(), format!("{old}\n{row}1,\"SQL\",{when}\n")).unwrap();
            fs::write(
                other.sessions_path(),
                format!("{CSV_HEADER}{row}2,\"Pray\",{when},soul,\"Subuh\"\n"),
            )
            .unwrap();
            assert_eq!(s.add_rows(&other.rows_to_send().unwrap()).unwrap(), 1);
            let rows = s.read_rows();
            assert_eq!((rows[0]["subject"].as_str(), rows.len()), ("SQL", 2));
            assert_eq!(
                (rows[1]["category"].as_str(), rows[1]["detail"].as_str()),
                ("soul", "Subuh")
            );
        }
    }
}
