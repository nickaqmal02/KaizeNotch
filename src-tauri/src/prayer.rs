// Prayer times: worked out on this computer from a place (latitude, longitude) and the date. Nothing
// is asked of the internet. Ten minutes before each prayer the pill shows a countdown to it.
//
// The sums are the well-known ones from PrayTimes.org (Hamid Zarrabi-Zadeh): the sun's declination
// and the equation of time for the day, then the hour at which the sun stands at a given angle.
// KaizeNotch on the Mac does the same sums (NotchCore/PrayerTimes.swift); the tests in both pin the
// same days to the same minutes. Calculated times can differ from a mosque's printed timetable by a
// few minutes (authorities round and add a safety margin of their own).
//
// The owner's choice lives in prayer.json, in the data folder, the same file in both apps.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use std::path::Path;

// The five prayers, named as the built-in "Pray" activity names its choices
pub const NAMES: [&str; 5] = ["Subuh", "Zohor", "Asar", "Maghrib", "Isyak"];
// How long before a prayer its countdown appears
pub const REMIND_MINUTES: i64 = 10;

// key, label, Subuh angle, Isyak angle, Isyak as minutes after Maghrib (0 = use the angle)
pub const METHODS: [(&str, &str, f64, f64, f64); 7] = [
    ("jakim", "Malaysia (JAKIM)", 18.0, 18.0, 0.0),
    ("sea", "Singapore, Indonesia, Brunei", 20.0, 18.0, 0.0),
    ("mwl", "Muslim World League", 18.0, 17.0, 0.0),
    ("isna", "North America (ISNA)", 15.0, 15.0, 0.0),
    ("egypt", "Egypt", 19.5, 17.5, 0.0),
    ("makkah", "Umm al-Qura, Makkah", 18.5, 0.0, 90.0),
    ("karachi", "Karachi", 18.0, 18.0, 0.0),
];

// name, latitude, longitude, the method usual there
pub const CITIES: [(&str, f64, f64, &str); 25] = [
    ("Kuala Lumpur", 3.139, 101.687, "jakim"),
    ("Shah Alam", 3.073, 101.518, "jakim"),
    ("Seremban", 2.726, 101.938, "jakim"),
    ("Melaka", 2.189, 102.250, "jakim"),
    ("Johor Bahru", 1.493, 103.741, "jakim"),
    ("Ipoh", 4.597, 101.090, "jakim"),
    ("George Town", 5.414, 100.329, "jakim"),
    ("Alor Setar", 6.121, 100.367, "jakim"),
    ("Kota Bharu", 6.125, 102.238, "jakim"),
    ("Kuala Terengganu", 5.330, 103.137, "jakim"),
    ("Kuantan", 3.807, 103.326, "jakim"),
    ("Kuching", 1.553, 110.359, "jakim"),
    ("Kota Kinabalu", 5.980, 116.073, "jakim"),
    ("Singapore", 1.352, 103.820, "sea"),
    ("Bandar Seri Begawan", 4.903, 114.940, "sea"),
    ("Jakarta", -6.208, 106.846, "sea"),
    ("Makkah", 21.389, 39.858, "makkah"),
    ("Madinah", 24.524, 39.569, "makkah"),
    ("Dubai", 25.205, 55.271, "mwl"),
    ("Cairo", 30.044, 31.236, "egypt"),
    ("Istanbul", 41.008, 28.978, "mwl"),
    ("Karachi", 24.861, 67.010, "karachi"),
    ("Dhaka", 23.810, 90.413, "karachi"),
    ("London", 51.507, -0.128, "mwl"),
    ("New York", 40.713, -74.006, "isna"),
];

// MARK: the owner's choice

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub enabled: bool,
    pub city: String,
    pub lat: f64,
    pub lon: f64,
    pub method: String,
    pub hanafi: bool, // the later Asar (shadow twice the length)
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            enabled: false,
            city: "Kuala Lumpur".into(),
            lat: 3.139,
            lon: 101.687,
            method: "jakim".into(),
            hanafi: false,
        }
    }
}

impl Settings {
    pub fn load(folder: &Path) -> Settings {
        std::fs::read_to_string(folder.join("prayer.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .and_then(|s| s.checked().ok())
            .unwrap_or_default()
    }

    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        crate::store::write_atomic(
            &folder.join("prayer.json"),
            serde_json::to_string_pretty(self)?.as_bytes(),
        )
    }

    // A place on Earth, a method this app knows, a name that fits the form
    pub fn checked(mut self) -> Result<Settings, String> {
        if !(self.lat.is_finite() && self.lon.is_finite())
            || self.lat.abs() > 90.0
            || self.lon.abs() > 180.0
        {
            return Err("Latitude is -90 to 90 and longitude is -180 to 180".into());
        }
        if !METHODS.iter().any(|m| m.0 == self.method) {
            self.method = "jakim".into();
        }
        self.city = self.city.trim().chars().take(40).collect();
        if self.city.is_empty() {
            self.city = "My place".into();
        }
        Ok(self)
    }
}

// MARK: the sums

fn fix(a: f64, m: f64) -> f64 {
    let r = a % m;
    if r < 0.0 {
        r + m
    } else {
        r
    }
}

fn julian(date: NaiveDate) -> f64 {
    let (mut y, mut m, d) = (date.year() as f64, date.month() as f64, date.day() as f64);
    if m <= 2.0 {
        y -= 1.0;
        m += 12.0;
    }
    let a = (y / 100.0).floor();
    let b = 2.0 - a + (a / 4.0).floor();
    (365.25 * (y + 4716.0)).floor() + (30.6001 * (m + 1.0)).floor() + d + b - 1524.5
}

// The sun on a Julian day: its declination (degrees) and the equation of time (hours)
fn sun(jd: f64) -> (f64, f64) {
    let d = jd - 2451545.0;
    let g = fix(357.529 + 0.98560028 * d, 360.0).to_radians();
    let q = fix(280.459 + 0.98564736 * d, 360.0);
    let l = fix(q + 1.915 * g.sin() + 0.020 * (2.0 * g).sin(), 360.0).to_radians();
    let e = (23.439 - 0.00000036 * d).to_radians();
    let ra = (e.cos() * l.sin()).atan2(l.cos()).to_degrees() / 15.0;
    (
        (e.sin() * l.sin()).asin().to_degrees(),
        q / 15.0 - fix(ra, 24.0),
    )
}

// The five times as hours of the local day (16.5 = 16:30), for a clock `tz` hours ahead of UTC.
// None where the sun never reaches the angle that day (far north or south, in summer).
pub fn hours(
    date: NaiveDate,
    lat: f64,
    lon: f64,
    tz: f64,
    method: &str,
    hanafi: bool,
) -> [Option<f64>; 5] {
    let m = METHODS
        .iter()
        .find(|m| m.0 == method)
        .unwrap_or(&METHODS[0]);
    let jd = julian(date) - lon / (15.0 * 24.0);
    let la = lat.to_radians();
    let noon = |t: f64| fix(12.0 - sun(jd + t).1, 24.0);
    // when the sun is `angle` degrees below the horizon, before or after noon
    let at_angle = |angle: f64, t: f64, before: bool| {
        let decl = sun(jd + t).0.to_radians();
        let x = (-angle.to_radians().sin() - decl.sin() * la.sin()) / (decl.cos() * la.cos());
        let h = x.acos().to_degrees() / 15.0;
        noon(t) + if before { -h } else { h }
    };
    let subuh = at_angle(m.2, 5.0 / 24.0, true);
    let zohor = noon(12.0 / 24.0);
    // Asar: a shadow as long as the thing (or twice, Hanafi), on top of its shadow at noon
    let asar = {
        let t = 13.0 / 24.0;
        let decl = sun(jd + t).0;
        let factor = if hanafi { 2.0 } else { 1.0 };
        let angle = -(1.0 / (factor + (lat - decl).abs().to_radians().tan()))
            .atan()
            .to_degrees();
        at_angle(angle, t, false)
    };
    let maghrib = at_angle(0.833, 18.0 / 24.0, false);
    let isyak = if m.4 > 0.0 {
        maghrib + m.4 / 60.0
    } else {
        at_angle(m.3, 18.0 / 24.0, false)
    };
    [subuh, zohor, asar, maghrib, isyak].map(|h| {
        let local = h + tz - lon / 15.0;
        local.is_finite().then_some(local)
    })
}

// MARK: for the page

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrayerTime {
    pub name: &'static str,
    pub at: i64,       // the moment, in milliseconds since 1970
    pub label: String, // "16:30"
    pub day: u8,       // 0 = today, 1 = tomorrow
}

// Today's and tomorrow's prayers, by this computer's clock, in order
pub fn schedule(s: &Settings, now: DateTime<Local>) -> Vec<PrayerTime> {
    let mut out = vec![];
    for day in 0..2u8 {
        let date = now.date_naive() + Duration::days(day as i64);
        let Some(midday) = date
            .and_hms_opt(12, 0, 0)
            .and_then(|t| Local.from_local_datetime(&t).single())
        else {
            continue;
        };
        let tz = midday.offset().local_minus_utc() as f64 / 3600.0;
        for (i, h) in hours(date, s.lat, s.lon, tz, &s.method, s.hanafi)
            .iter()
            .enumerate()
        {
            if let Some(h) = h {
                let at = midday + Duration::minutes((h * 60.0).round() as i64 - 720);
                out.push(PrayerTime {
                    name: NAMES[i],
                    at: at.timestamp_millis(),
                    label: at.format("%H:%M").to_string(),
                    day,
                });
            }
        }
    }
    out
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct City {
    name: &'static str,
    lat: f64,
    lon: f64,
    method: &'static str,
}

#[derive(Serialize)]
pub struct MethodView {
    key: &'static str,
    label: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub settings: Settings,
    pub times: Vec<PrayerTime>, // empty while it is switched off
    pub cities: Vec<City>,
    pub methods: Vec<MethodView>,
    pub remind_minutes: i64,
}

// KAIZENOTCH_PRAYER_TEST=9 (testing): the next prayer is moved to 9 minutes after the app started
fn test_moment() -> Option<i64> {
    static AT: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| {
        let minutes: f64 = std::env::var("KAIZENOTCH_PRAYER_TEST").ok()?.parse().ok()?;
        Some(Local::now().timestamp_millis() + (minutes * 60_000.0) as i64)
    })
}

pub fn view(folder: &Path, now: DateTime<Local>) -> View {
    let settings = Settings::load(folder);
    let mut times = if settings.enabled {
        schedule(&settings, now)
    } else {
        vec![]
    };
    if let Some(at) = test_moment() {
        let started = at.min(now.timestamp_millis());
        if let Some(next) = times.iter_mut().find(|t| t.at > started) {
            next.at = at;
        }
    }
    View {
        times,
        settings,
        cities: CITIES
            .iter()
            .map(|c| City {
                name: c.0,
                lat: c.1,
                lon: c.2,
                method: c.3,
            })
            .collect(),
        methods: METHODS
            .iter()
            .map(|m| MethodView {
                key: m.0,
                label: m.1,
            })
            .collect(),
        remind_minutes: REMIND_MINUTES,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hhmm(h: Option<f64>) -> String {
        let m = (h.unwrap() * 60.0).round() as i64;
        format!("{:02}:{:02}", m / 60, m % 60)
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn all(
        date: NaiveDate,
        lat: f64,
        lon: f64,
        tz: f64,
        method: &str,
        hanafi: bool,
    ) -> Vec<String> {
        hours(date, lat, lon, tz, method, hanafi)
            .into_iter()
            .map(hhmm)
            .collect()
    }

    #[test]
    fn zohor_is_when_the_sun_is_highest() {
        // Greenwich at the September equinox: the sun crosses the meridian about 7 minutes before
        // 12:00 (the equation of time), so Zohor is within a minute or two of 11:53
        let h = hours(day(2026, 9, 23), 51.48, 0.0, 0.0, "mwl", false);
        let zohor = h[1].unwrap() * 60.0;
        assert!((zohor - 713.0).abs() < 2.5, "Zohor at {zohor} minutes");
        // on the equator at an equinox, Maghrib is six hours after Zohor (plus the sun's own width
        // and the bending of light: about four minutes)
        let e = hours(day(2026, 3, 20), 0.0, 0.0, 0.0, "mwl", false);
        let gap = (e[3].unwrap() - e[1].unwrap()) * 60.0;
        assert!((gap - 364.0).abs() < 2.0, "Zohor to Maghrib: {gap} minutes");
    }

    #[test]
    fn the_five_come_in_order_and_hanafi_asar_is_later() {
        for (lat, lon, tz) in [
            (3.139, 101.687, 8.0),
            (51.507, -0.128, 0.0),
            (-6.208, 106.846, 7.0),
        ] {
            let h = hours(day(2026, 12, 5), lat, lon, tz, "mwl", false);
            let v: Vec<f64> = h.iter().map(|x| x.unwrap()).collect();
            assert!(v.windows(2).all(|w| w[0] < w[1]), "{v:?}");
            let hanafi = hours(day(2026, 12, 5), lat, lon, tz, "mwl", true);
            assert!(hanafi[2].unwrap() > v[2]);
            assert_eq!(hanafi[1], h[1]);
        }
    }

    #[test]
    fn a_northern_summer_night_has_no_isyak_by_angle() {
        // 60 degrees north in June: the sun never gets 17 degrees below the horizon
        let h = hours(day(2026, 6, 21), 60.0, 25.0, 3.0, "mwl", false);
        assert!(h[4].is_none() && h[0].is_none());
        assert!(h[1].is_some() && h[3].is_some());
    }

    // The same days, to the minute, as NotchCore/PrayerTimes.swift on the Mac
    #[test]
    fn known_days_stay_the_same_to_the_minute() {
        assert_eq!(
            all(day(2026, 12, 5), 3.139, 101.687, 8.0, "jakim", false),
            PINNED_KL
        );
        assert_eq!(
            all(day(2026, 6, 21), 21.389, 39.858, 3.0, "makkah", false),
            PINNED_MAKKAH
        );
        assert_eq!(
            all(day(2026, 3, 1), 51.507, -0.128, 0.0, "mwl", true),
            PINNED_LONDON
        );
    }
    const PINNED_KL: [&str; 5] = ["05:51", "13:04", "16:28", "19:02", "20:17"];
    const PINNED_MAKKAH: [&str; 5] = ["04:11", "12:22", "15:42", "19:05", "20:35"];
    const PINNED_LONDON: [&str; 5] = ["04:55", "12:13", "15:48", "17:41", "19:25"];

    #[test]
    fn settings_are_checked_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(dir.path()), Settings::default());
        let s = Settings {
            enabled: true,
            city: "  Kuching ".into(),
            lat: 1.553,
            lon: 110.359,
            method: "nonsense".into(),
            hanafi: false,
        }
        .checked()
        .unwrap();
        assert_eq!((s.city.as_str(), s.method.as_str()), ("Kuching", "jakim"));
        s.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()), s);
        assert!(Settings {
            lat: 123.0,
            ..Settings::default()
        }
        .checked()
        .is_err());
    }

    #[test]
    fn the_schedule_is_today_and_tomorrow_in_order() {
        let s = Settings {
            enabled: true,
            ..Settings::default()
        };
        let list = schedule(&s, Local::now());
        assert_eq!(list.len(), 10);
        assert!(list.windows(2).all(|w| w[0].at < w[1].at));
        assert_eq!(list[0].name, "Subuh");
        assert_eq!((list[4].day, list[5].day), (0, 1));
    }
}
