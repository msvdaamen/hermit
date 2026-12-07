//! Dates in words: `tomorrow`, `next friday`, `monday in 3 weeks`,
//! `10 days ago`, `2 weeks from friday`.

use jiff::civil::{Date, Weekday};
use jiff::{Span, ToSpan as _};

/// The date `query` names, counted from `today`, or `None` when it names none.
pub fn evaluate(query: &str, today: Date) -> Option<Date> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    match words.as_slice() {
        [] => None,
        ["in", span @ ..] => today.checked_add(span_of(span)?).ok(),
        [span @ .., "ago"] => today.checked_sub(span_of(span)?).ok(),
        [span @ .., "from", "now"] => today.checked_add(span_of(span)?).ok(),
        words => {
            if let Some(ix) = words
                .iter()
                .position(|word| matches!(*word, "from" | "after" | "before"))
            {
                let (span, day) = (span_of(&words[..ix])?, day_of(&words[ix + 1..], today)?);
                return if words[ix] == "before" {
                    day.checked_sub(span).ok()
                } else {
                    day.checked_add(span).ok()
                };
            }
            if let Some(ix) = words.iter().position(|word| *word == "in") {
                let day = day_of(&words[..ix], today)?;
                return day.checked_add(span_of(&words[ix + 1..])?).ok();
            }
            // An abbreviated weekday on its own, such as `thu`, is more likely
            // the start of an app's name, such as Thunderbird.
            if let [word] = words
                && !word.ends_with("day")
                && weekday(word).is_some()
            {
                return None;
            }
            day_of(words, today)
        }
    }
}

/// Says how far `date` is from `today`: "Tomorrow", "In 21 days".
pub fn distance(date: Date, today: Date) -> String {
    let days = today.until(date).map_or(0, |span| span.get_days());
    match days {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        -1 => "Yesterday".to_owned(),
        2.. => format!("In {days} days"),
        _ => format!("{} days ago", -days),
    }
}

/// A day named on its own: `today`, `friday`, `next friday`, `last friday`,
/// `next week`.
fn day_of(words: &[&str], today: Date) -> Option<Date> {
    match words {
        ["today"] => Some(today),
        ["tomorrow"] => today.tomorrow().ok(),
        ["yesterday"] => today.yesterday().ok(),
        // The coming one; a week from today when it is that day today.
        [day] | ["next", day] if weekday(day).is_some() => today.nth_weekday(1, weekday(day)?).ok(),
        ["last", day] if weekday(day).is_some() => today.nth_weekday(-1, weekday(day)?).ok(),
        ["next", unit] => today.checked_add(span_of(&["1", unit])?).ok(),
        ["last", unit] => today.checked_sub(span_of(&["1", unit])?).ok(),
        _ => None,
    }
}

/// A length of time: `3 weeks`, `a month`.
fn span_of(words: &[&str]) -> Option<Span> {
    let [count, unit] = words else {
        return None;
    };
    let count: i64 = match *count {
        "a" | "an" | "one" => 1,
        "two" => 2,
        "three" => 3,
        count => count
            .parse()
            .ok()
            .filter(|count| (0..=10_000).contains(count))?,
    };
    let unit = unit.strip_suffix('s').unwrap_or(unit);
    match unit {
        "day" => Some(count.days()),
        "week" => Some(count.weeks()),
        "fortnight" => Some((count * 2).weeks()),
        "month" => Some(count.months()),
        "year" => Some(count.years()),
        _ => None,
    }
}

fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "monday" | "mon" => Weekday::Monday,
        "tuesday" | "tue" | "tues" => Weekday::Tuesday,
        "wednesday" | "wed" => Weekday::Wednesday,
        "thursday" | "thu" | "thurs" => Weekday::Thursday,
        "friday" | "fri" => Weekday::Friday,
        "saturday" | "sat" => Weekday::Saturday,
        "sunday" | "sun" => Weekday::Sunday,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    /// A Monday.
    const TODAY: Date = date(2026, 11, 30);

    fn eval(query: &str) -> Option<Date> {
        evaluate(query, TODAY)
    }

    #[test]
    fn names_days_relative_to_today() {
        assert_eq!(eval("today"), Some(TODAY));
        assert_eq!(eval("Tomorrow"), Some(date(2026, 12, 1)));
        assert_eq!(eval("yesterday"), Some(date(2026, 11, 29)));
    }

    #[test]
    fn names_the_coming_or_last_weekday() {
        assert_eq!(eval("friday"), Some(date(2026, 12, 4)));
        assert_eq!(eval("next fri"), Some(date(2026, 12, 4)));
        assert_eq!(eval("fri in 2 weeks"), Some(date(2026, 12, 18)));
        // Today is a Monday: the next one is a week away.
        assert_eq!(eval("monday"), Some(date(2026, 12, 7)));
        assert_eq!(eval("last friday"), Some(date(2026, 11, 27)));
    }

    #[test]
    fn counts_spans_from_a_day() {
        assert_eq!(eval("monday in 3 weeks"), Some(date(2026, 12, 28)));
        assert_eq!(eval("in 2 days"), Some(date(2026, 12, 2)));
        assert_eq!(eval("10 days ago"), Some(date(2026, 11, 20)));
        assert_eq!(eval("a week from friday"), Some(date(2026, 12, 11)));
        assert_eq!(eval("3 months from now"), Some(date(2027, 2, 28)));
        assert_eq!(eval("2 days before tomorrow"), Some(date(2026, 11, 29)));
        assert_eq!(eval("next year"), Some(date(2027, 11, 30)));
    }

    #[test]
    fn ignores_other_queries() {
        for query in [
            "",
            "firefox",
            "in",
            "3 weeks",
            "friday night",
            "5 km in mi",
            "sun 2",
            "thu",
            "mon",
            "sun",
            "sat",
            "wed",
        ] {
            assert_eq!(eval(query), None, "{query}");
        }
    }

    #[test]
    fn says_how_far_a_date_is() {
        assert_eq!(distance(TODAY, TODAY), "Today");
        assert_eq!(distance(date(2026, 12, 1), TODAY), "Tomorrow");
        assert_eq!(distance(date(2026, 12, 21), TODAY), "In 21 days");
        assert_eq!(distance(date(2026, 11, 20), TODAY), "10 days ago");
    }
}
