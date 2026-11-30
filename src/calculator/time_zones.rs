//! The time elsewhere: `time in tokyo`, `london time`, `3pm in new york`,
//! `9:30 london to pst`.

use std::collections::HashMap;
use std::sync::OnceLock;

use jiff::ZonedDateTime;
use jiff::civil::Time;
use jiff::tz::{self, TimeZone};

/// Common abbreviations and names for places the time zone database does not
/// name, each with the zone it means. An abbreviation such as `EST` stands
/// for its region, whose clocks also change for summer.
const ALIASES: &[(&str, &str)] = &[
    ("utc", "UTC"),
    ("gmt", "UTC"),
    ("est", "America/New_York"),
    ("edt", "America/New_York"),
    ("et", "America/New_York"),
    ("cst", "America/Chicago"),
    ("cdt", "America/Chicago"),
    ("ct", "America/Chicago"),
    ("mst", "America/Denver"),
    ("mdt", "America/Denver"),
    ("mt", "America/Denver"),
    ("pst", "America/Los_Angeles"),
    ("pdt", "America/Los_Angeles"),
    ("pt", "America/Los_Angeles"),
    ("bst", "Europe/London"),
    ("wet", "Europe/Lisbon"),
    ("cet", "Europe/Paris"),
    ("cest", "Europe/Paris"),
    ("eet", "Europe/Athens"),
    ("msk", "Europe/Moscow"),
    ("ist", "Asia/Kolkata"),
    ("sgt", "Asia/Singapore"),
    ("hkt", "Asia/Hong_Kong"),
    ("jst", "Asia/Tokyo"),
    ("kst", "Asia/Seoul"),
    ("aest", "Australia/Sydney"),
    ("aedt", "Australia/Sydney"),
    ("awst", "Australia/Perth"),
    ("nzst", "Pacific/Auckland"),
    ("nzdt", "Pacific/Auckland"),
    ("nyc", "America/New_York"),
    ("washington", "America/New_York"),
    ("boston", "America/New_York"),
    ("miami", "America/New_York"),
    ("atlanta", "America/New_York"),
    ("dallas", "America/Chicago"),
    ("houston", "America/Chicago"),
    ("san francisco", "America/Los_Angeles"),
    ("sf", "America/Los_Angeles"),
    ("seattle", "America/Los_Angeles"),
    ("la", "America/Los_Angeles"),
    ("beijing", "Asia/Shanghai"),
    ("delhi", "Asia/Kolkata"),
    ("new delhi", "Asia/Kolkata"),
    ("mumbai", "Asia/Kolkata"),
    ("bangalore", "Asia/Kolkata"),
    ("india", "Asia/Kolkata"),
    ("china", "Asia/Shanghai"),
    ("japan", "Asia/Tokyo"),
    ("korea", "Asia/Seoul"),
    ("uk", "Europe/London"),
    ("england", "Europe/London"),
    ("germany", "Europe/Berlin"),
    ("france", "Europe/Paris"),
    ("spain", "Europe/Madrid"),
    ("italy", "Europe/Rome"),
    ("netherlands", "Europe/Amsterdam"),
    ("holland", "Europe/Amsterdam"),
    ("belgium", "Europe/Brussels"),
    ("switzerland", "Europe/Zurich"),
    ("poland", "Europe/Warsaw"),
    ("brazil", "America/Sao_Paulo"),
    ("sao paulo", "America/Sao_Paulo"),
    ("mexico", "America/Mexico_City"),
    // Names other languages give cities, where they differ too much from the
    // English one to be found as a typo of it.
    ("wenen", "Europe/Vienna"),
    ("wien", "Europe/Vienna"),
    ("moskou", "Europe/Moscow"),
    ("moskau", "Europe/Moscow"),
    ("peking", "Asia/Shanghai"),
    ("praag", "Europe/Prague"),
    ("prag", "Europe/Prague"),
    ("warschau", "Europe/Warsaw"),
    ("rijsel", "Europe/Paris"),
];

/// Phrases that ask for the time in a place before it: `time in tokyo`,
/// `now in london`, `time london`.
const PREFIXES: &[&str] = &[
    "what time is it in ",
    "what's the time in ",
    "whats the time in ",
    "what time in ",
    "current time in ",
    "local time in ",
    "time in ",
    "time at ",
    "now in ",
    "now at ",
    "time ",
    "now ",
];
/// … and after it: `tokyo time`, `london now`.
const SUFFIXES: &[&str] = &[" current time", " local time", " time now", " time", " now"];

/// A time somewhere, and the name of the place.
#[derive(Debug, PartialEq)]
pub struct PlaceTime {
    pub time: ZonedDateTime,
    pub place: String,
}

/// The time `query` asks for, with `now` as the time here, or `None` when it
/// asks for none.
pub fn evaluate(query: &str, now: &ZonedDateTime) -> Option<PlaceTime> {
    let query = query.trim().to_lowercase();
    let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
    let query = query.trim_end_matches('?');

    // Only a phrase that clearly asks for a place, such as `time in`, lets
    // the place be misspelled or cut short: `free time` or `time shi` (on
    // the way to Timeshift) must not read as Freetown or Shiprock.
    let places = PREFIXES
        .iter()
        .filter_map(|prefix| {
            let matching = if prefix.ends_with(" in ") || prefix.ends_with(" at ") {
                Matching::Forgiving
            } else {
                Matching::Exact
            };
            Some((query.strip_prefix(prefix)?, matching))
        })
        .chain(
            SUFFIXES
                .iter()
                .filter_map(|suffix| Some((query.strip_suffix(suffix)?, Matching::Exact))),
        );
    for (place, matching) in places {
        if let Some(zone) = zone(place, matching, now) {
            return Some(place_time(now.with_time_zone(zone)));
        }
    }
    convert(query, now)
}

/// `3pm in tokyo`, `15:00 london to new york`: a time here or in one place,
/// in another.
fn convert(query: &str, now: &ZonedDateTime) -> Option<PlaceTime> {
    let (from, to) = [" in ", " to "]
        .iter()
        .filter_map(|separator| query.rsplit_once(separator))
        .max_by_key(|(from, _)| from.len())?;
    // A time of day has to come first, so the places may be forgiving.
    let target = zone(to, Matching::Forgiving, now)?;
    let words: Vec<&str> = from.split_whitespace().collect();
    // The time may be written in up to two words, as in `3 pm`; the place
    // it is in, if any, follows.
    let (time, source) = (1..=words.len().min(2)).rev().find_map(|len| {
        let time = clock(&words[..len].concat(), now)?;
        let place = words[len..].join(" ");
        let source = if place.is_empty() {
            now.time_zone().clone()
        } else {
            zone(&place, Matching::Forgiving, now)?
        };
        Some((time, source))
    })?;
    let day = now.with_time_zone(source.clone()).date();
    let at = day.to_datetime(time).to_zoned_datetime(source).ok()?;
    Some(place_time(at.with_time_zone(target)))
}

/// A time of day, such as `3pm`, `3:30pm`, `15:00`, `noon` or `now`.
fn clock(text: &str, now: &ZonedDateTime) -> Option<Time> {
    match text {
        "now" => return Some(now.time()),
        "noon" | "midday" => return Some(Time::constant(12, 0, 0, 0)),
        "midnight" => return Some(Time::constant(0, 0, 0, 0)),
        _ => {}
    }
    let (digits, half) = if let Some(digits) = text.strip_suffix("am") {
        (digits, Some(0))
    } else if let Some(digits) = text.strip_suffix("pm") {
        (digits, Some(12))
    } else {
        (text, None)
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute.parse().ok()?),
        // Without `am` or `pm`, only `15:00` reads as a time, not `15`.
        None if half.is_some() => (digits, 0),
        _ => return None,
    };
    let hour: i8 = hour.parse().ok()?;
    let hour = match half {
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(half) => hour % 12 + half,
        None => hour,
    };
    Time::new(hour, minute, 0, 0).ok()
}

/// The zone `place` names, or `None` when it names none. `here` and `local`
/// are where Hermit is.
///
/// A place is a city (`tokyo`), an abbreviation (`pst`) or a zone's name
/// (`europe/london`). With [`Matching::Forgiving`] it may also be the start
/// of a name only one place has (`los ang`), or a name with a letter or two
/// wrong (`londen`, `parijs`).
fn zone(place: &str, matching: Matching, now: &ZonedDateTime) -> Option<TimeZone> {
    let place = place.trim();
    if matches!(place, "here" | "local") {
        return Some(now.time_zone().clone());
    }
    if place.contains('/') {
        return tz::db().get(place).ok();
    }
    let places = places();
    let name = match (places.get(place), matching) {
        (Some(name), _) => name,
        (None, Matching::Exact) => return None,
        (None, Matching::Forgiving) => {
            by_prefix(place, places).or_else(|| by_spelling(place, places))?
        }
    };
    tz::db().get(name).ok()
}

/// How closely a place must be written to be found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Matching {
    /// As a place is named.
    Exact,
    /// Also cut short or misspelled.
    Forgiving,
}

/// The zone of the only place whose name starts with `place`.
fn by_prefix<'a>(place: &str, places: &'a HashMap<String, String>) -> Option<&'a String> {
    if place.chars().count() < MIN_PREFIX {
        return None;
    }
    only_zone(
        places
            .iter()
            .filter(|(name, _)| name.starts_with(place))
            .map(|(_, zone)| zone),
    )
}

/// The zone of the place whose name is closest to `place`, allowing a typo
/// in a short name and two in a long one, when no other place is as close.
fn by_spelling<'a>(place: &str, places: &'a HashMap<String, String>) -> Option<&'a String> {
    let typos = match place.chars().count() {
        ..4 => return None,
        4..8 => 1,
        8.. => 2,
    };
    let mut best = usize::MAX;
    let mut closest = Vec::new();
    for (name, zone) in places {
        let distance = edit_distance(place, name);
        if distance > typos || distance > best {
            continue;
        }
        if distance < best {
            best = distance;
            closest.clear();
        }
        closest.push(zone);
    }
    only_zone(closest.into_iter())
}

/// The zone all of `zones` name, or `None` when they name none or several.
fn only_zone<'a>(mut zones: impl Iterator<Item = &'a String>) -> Option<&'a String> {
    let first = zones.next()?;
    zones.all(|zone| zone == first).then_some(first)
}

/// How many letters must be added, removed, changed or swapped with the next
/// to turn `a` into `b`.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    // Three rows of the usual table: two back, one back, and this one.
    let mut before: Vec<usize> = Vec::new();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            row[j] = (previous[j] + 1)
                .min(row[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        before = std::mem::replace(&mut previous, row);
    }
    previous[b.len()]
}

/// Typing this much of a name finds the place, if no other starts the same.
const MIN_PREFIX: usize = 3;

/// Every place a zone can be found by, lowercase, with the zone's name:
/// each city the time zone database names (`new york` for
/// `America/New_York`), and each of [`ALIASES`].
fn places() -> &'static HashMap<String, String> {
    static PLACES: OnceLock<HashMap<String, String>> = OnceLock::new();
    PLACES.get_or_init(|| {
        let mut places: HashMap<String, String> = HashMap::new();
        for name in tz::db().available() {
            let name = name.as_str();
            if !name.contains('/') || name.starts_with("Etc/") {
                continue;
            }
            let city = city_of(name).to_lowercase();
            // The shortest name for each city: `Asia/Tokyo` over a copy such
            // as `posix/Asia/Tokyo`.
            match places.get(&city) {
                Some(known) if known.len() <= name.len() => {}
                _ => {
                    places.insert(city, name.to_owned());
                }
            }
        }
        for (alias, name) in ALIASES {
            places.insert((*alias).to_owned(), (*name).to_owned());
        }
        places
    })
}

/// The city a zone is named for: `New York` for `America/New_York`.
fn city_of(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).replace('_', " ")
}

fn place_time(time: ZonedDateTime) -> PlaceTime {
    let place = match time.time_zone().iana_name() {
        Some("UTC") | None => "UTC".to_owned(),
        Some(name) => city_of(name),
    };
    PlaceTime { time, place }
}

/// The offset from UTC, as `UTC+9`, `UTC+5:30` or `UTC−3`.
pub fn utc_offset(time: &ZonedDateTime) -> String {
    let seconds = time.offset().seconds();
    if seconds == 0 {
        return "UTC".to_owned();
    }
    let sign = if seconds < 0 { '−' } else { '+' };
    let (hours, minutes) = (seconds.abs() / 3600, seconds.abs() % 3600 / 60);
    if minutes == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{minutes:02}")
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    /// Noon in Amsterdam, on a Monday in winter.
    fn now() -> ZonedDateTime {
        date(2026, 11, 30)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(tz::db().get("Europe/Amsterdam").unwrap())
            .unwrap()
    }

    /// The time, as `Mon 20:00 Tokyo`.
    fn eval(query: &str) -> Option<String> {
        evaluate(query, &now())
            .map(|answer| format!("{} {}", answer.time.strftime("%a %H:%M"), answer.place))
    }

    #[test]
    fn tells_the_time_in_a_place() {
        assert_eq!(eval("time in tokyo").as_deref(), Some("Mon 20:00 Tokyo"));
        assert_eq!(eval("New York time").as_deref(), Some("Mon 06:00 New York"));
        assert_eq!(eval("now in UTC").as_deref(), Some("Mon 11:00 UTC"));
        assert_eq!(
            eval("time in europe/london").as_deref(),
            Some("Mon 11:00 London")
        );
        assert_eq!(eval("time in sf").as_deref(), Some("Mon 03:00 Los Angeles"));
    }

    #[test]
    fn asks_for_the_time_in_many_ways() {
        for query in [
            "now in london",
            "time london",
            "london now",
            "london time now",
            "What's the time in London?",
            "local time in london",
        ] {
            assert_eq!(eval(query).as_deref(), Some("Mon 11:00 London"), "{query}");
        }
        assert_eq!(eval("local time").as_deref(), Some("Mon 12:00 Amsterdam"));
    }

    #[test]
    fn finds_a_place_from_a_misspelling_or_its_start() {
        assert_eq!(eval("now in londen").as_deref(), Some("Mon 11:00 London"));
        assert_eq!(eval("time in parijs").as_deref(), Some("Mon 12:00 Paris"));
        assert_eq!(eval("time in berlijn").as_deref(), Some("Mon 12:00 Berlin"));
        assert_eq!(eval("time in lodnon").as_deref(), Some("Mon 11:00 London"));
        assert_eq!(
            eval("time in los ang").as_deref(),
            Some("Mon 03:00 Los Angeles")
        );
        assert_eq!(eval("wenen time").as_deref(), Some("Mon 12:00 Vienna"));
        assert_eq!(eval("3pm in londen").as_deref(), Some("Mon 14:00 London"));
        // Several places start with these, or are as close.
        assert_eq!(eval("time in san"), None);
        assert_eq!(eval("time in lon"), None);
    }

    #[test]
    fn edit_distance_counts_typos() {
        assert_eq!(edit_distance("london", "london"), 0);
        assert_eq!(edit_distance("londen", "london"), 1);
        assert_eq!(edit_distance("lodnon", "london"), 1);
        assert_eq!(edit_distance("parijs", "paris"), 1);
        assert_eq!(edit_distance("", "paris"), 5);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn converts_a_time_here_or_elsewhere() {
        assert_eq!(eval("3pm in tokyo").as_deref(), Some("Mon 23:00 Tokyo"));
        assert_eq!(eval("9 pm to tokyo").as_deref(), Some("Tue 05:00 Tokyo"));
        assert_eq!(
            eval("15:30 london in est").as_deref(),
            Some("Mon 10:30 New York")
        );
        assert_eq!(
            eval("9:30 london to pst").as_deref(),
            Some("Mon 01:30 Los Angeles")
        );
        assert_eq!(
            eval("noon pst to local").as_deref(),
            Some("Mon 21:00 Amsterdam")
        );
        assert_eq!(
            eval("12am new york to ist").as_deref(),
            Some("Mon 10:30 Kolkata")
        );
    }

    #[test]
    fn ignores_other_queries() {
        for query in [
            "firefox",
            "time",
            "tokyo",
            "5 km in mi",
            "100 usd to eur",
            "15 in tokyo",
            "13pm in tokyo",
            "monday in 3 weeks",
            "time in nowhere",
            "screen time",
            "free time",
            "time shi",
            "berlijn time",
            "now playing",
            "time tracker",
            "time",
            "now",
        ] {
            assert_eq!(eval(query), None, "{query}");
        }
    }

    #[test]
    fn writes_offsets_from_utc() {
        let at = |zone: &str| now().with_time_zone(tz::db().get(zone).unwrap());
        assert_eq!(utc_offset(&at("Asia/Tokyo")), "UTC+9");
        assert_eq!(utc_offset(&at("Asia/Kolkata")), "UTC+5:30");
        assert_eq!(utc_offset(&at("America/Sao_Paulo")), "UTC−3");
        assert_eq!(utc_offset(&at("UTC")), "UTC");
    }
}
