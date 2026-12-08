//! Orders items by how well they match what the user typed, and how often
//! and recently the user opened them.

use std::cmp::Reverse;

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// The text an item is matched on.
pub struct MatchText<'a> {
    /// What the item is called. A match here ranks above any other.
    pub title: &'a str,
    /// The title and every other word the item is found by.
    pub all: &'a str,
    /// How often and recently the user opened the item: see
    /// [`Usage::score`](crate::usage::Usage::score).
    pub usage: f64,
}

/// The most that usage adds to a match's score: about a character and a
/// half of a close match. Enough to decide between matches of about the same
/// quality, such as Files and Firefox for "f", or Visual Studio Code and
/// Codecs for "code"; not enough to lift letters spread across a title, such
/// as "term" in "The Equalizer Room", above a close match like "Terminal".
/// Each letter typed widens that gap, so a few more always find the item.
const MAX_USAGE_BONUS: f64 = 24.;

/// The usage that earns half of [`MAX_USAGE_BONUS`]: one recent open, enough
/// to lift an app's later word above another app's prefix. More opens earn
/// less and less, so a habit settles rather than growing without end.
const HALF_BONUS_USAGE: f64 = 1.;

/// What `usage` adds to a match's score.
fn usage_bonus(usage: f64) -> u32 {
    if usage.is_nan() || usage <= 0. {
        return 0;
    }
    (MAX_USAGE_BONUS * (1. - HALF_BONUS_USAGE / (usage + HALF_BONUS_USAGE))).round() as u32
}

/// Where an item matched. Declared best first, so it sorts before the score.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Field {
    Title,
    Other,
}

/// Fuzzy-matches a query against items. Reuse one: the matcher keeps a
/// sizeable scratch buffer.
pub struct Ranker {
    matcher: Matcher,
    haystack: Vec<char>,
}

impl Default for Ranker {
    fn default() -> Self {
        Self::new()
    }
}

impl Ranker {
    pub fn new() -> Self {
        let mut config = Config::DEFAULT;
        // People type the start of a name: "fi" should find Firefox first.
        config.prefer_prefix = true;
        Self {
            matcher: Matcher::new(config),
            haystack: Vec::new(),
        }
    }

    /// The indices of the items that match `query`, best match first.
    ///
    /// Each word of the query must match, in any order. Every match in the
    /// title ranks above every match that needs the other words, however
    /// loose; within each group the higher score wins, with a bonus for
    /// usage, then the shorter title, then the items' own order. A blank
    /// query matches every item, in their own order.
    pub fn rank<'a, T>(
        &mut self,
        query: &str,
        items: &'a [T],
        text: impl Fn(&'a T) -> MatchText<'a>,
    ) -> Vec<usize> {
        // `Fuzzy` treats every character literally; fzf's `^`, `$`, `!` and `'`
        // operators would only surprise people typing an app's name.
        let pattern = Pattern::new(
            query,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        if pattern.atoms.is_empty() {
            return (0..items.len()).collect();
        }

        let mut ranked: Vec<(Field, Reverse<u32>, usize, usize)> = items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| {
                let text = text(item);
                let (field, score) = match self.score(&pattern, text.title) {
                    Some(score) => (Field::Title, score),
                    None => (Field::Other, self.score(&pattern, text.all)?),
                };
                let score = score + usage_bonus(text.usage);
                Some((field, Reverse(score), text.title.chars().count(), ix))
            })
            .collect();
        ranked.sort_unstable();
        ranked.into_iter().map(|(_, _, _, ix)| ix).collect()
    }

    fn score(&mut self, pattern: &Pattern, haystack: &str) -> Option<u32> {
        pattern.score(
            Utf32Str::new(haystack, &mut self.haystack),
            &mut self.matcher,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names and other words, in the order a catalog lists them.
    const APPS: &[(&str, &str)] = &[
        ("Alacritty", "Terminal"),
        ("Firefox", "Web Browser Internet WWW"),
        ("Files", "File Manager Folder Explorer"),
        ("Settings", "Preferences Control Panel"),
        ("Terminal", "Console Shell"),
        ("Visual Studio Code", "Text Editor Development IDE"),
        ("Wireshark", "Network Analyzer"),
    ];

    fn rank(query: &str) -> Vec<&'static str> {
        rank_used(query, APPS, &[])
    }

    /// Ranks `apps` for `query`, with the usage of those named in `usage`.
    fn rank_used(
        query: &str,
        apps: &[(&'static str, &str)],
        usage: &[(&str, f64)],
    ) -> Vec<&'static str> {
        let items: Vec<(&str, String, f64)> = apps
            .iter()
            .map(|(title, terms)| {
                let usage = usage
                    .iter()
                    .find(|(used, _)| used == title)
                    .map_or(0., |(_, usage)| *usage);
                (*title, format!("{title} {terms}"), usage)
            })
            .collect();
        Ranker::new()
            .rank(query, &items, |(title, all, usage)| MatchText {
                title,
                all,
                usage: *usage,
            })
            .into_iter()
            .map(|ix| apps[ix].0)
            .collect()
    }

    #[test]
    fn a_blank_query_keeps_every_item_in_order() {
        let all: Vec<_> = APPS.iter().map(|(title, _)| *title).collect();
        assert_eq!(rank(""), all);
        assert_eq!(rank("   "), all);
    }

    #[test]
    fn a_name_prefix_ranks_first() {
        assert_eq!(rank("fi").first(), Some(&"Files"));
        assert_eq!(rank("fire").first(), Some(&"Firefox"));
    }

    #[test]
    fn ignores_case() {
        assert_eq!(rank("FIREFOX"), ["Firefox"]);
    }

    #[test]
    fn matches_word_initials() {
        assert_eq!(rank("vsc").first(), Some(&"Visual Studio Code"));
    }

    #[test]
    fn matches_every_word_in_any_order() {
        assert_eq!(rank("code studio"), ["Visual Studio Code"]);
    }

    #[test]
    fn finds_items_by_their_other_words() {
        assert_eq!(rank("browser"), ["Firefox"]);
        assert_eq!(rank("network"), ["Wireshark"]);
    }

    #[test]
    fn a_title_match_outranks_an_other_words_match() {
        // Alacritty is listed first, but only its other words say "Terminal".
        assert_eq!(rank("terminal"), ["Terminal", "Alacritty"]);
    }

    #[test]
    fn a_loose_title_match_outranks_a_close_other_words_match() {
        // "Browser" in Firefox's other words matches far closer than the
        // scattered letters in this title, but the title still comes first.
        let items = [
            ("Firefox", "Firefox Web Browser"),
            // Scores 89 here, under half of the 193 Firefox's words score.
            (
                "Cabaret Folio Inkwell Lasso Opera Diner",
                "Cabaret Folio Inkwell Lasso Opera Diner",
            ),
        ];
        let ranked = Ranker::new().rank("browser", &items, |(title, all)| MatchText {
            title,
            all,
            usage: 0.,
        });
        assert_eq!(ranked, [1, 0]);
    }

    #[test]
    fn leaves_out_items_that_do_not_match() {
        assert!(rank("zzz").is_empty());
    }

    #[test]
    fn one_open_decides_between_equal_matches() {
        assert_eq!(rank("f")[..2], ["Files", "Firefox"]);
        assert_eq!(
            rank_used("f", APPS, &[("Firefox", 1.)])[..2],
            ["Firefox", "Files"]
        );
    }

    #[test]
    fn one_open_lifts_a_later_word_above_a_prefix() {
        let apps = &[("Codecs", ""), ("Visual Studio Code", "")];
        assert_eq!(
            rank_used("code", apps, &[]),
            ["Codecs", "Visual Studio Code"]
        );
        assert_eq!(
            rank_used("code", apps, &[("Visual Studio Code", 1.)]),
            ["Visual Studio Code", "Codecs"]
        );
    }

    #[test]
    fn usage_does_not_lift_a_scattered_match_above_a_close_one() {
        let apps = &[("The Equalizer Room", ""), ("Terminal", "")];
        assert_eq!(
            rank_used("term", apps, &[("The Equalizer Room", 1000.)]),
            ["Terminal", "The Equalizer Room"]
        );
    }

    #[test]
    fn usage_does_not_lift_an_other_words_match_above_a_title_match() {
        assert_eq!(
            rank_used("terminal", APPS, &[("Alacritty", 1000.)]),
            ["Terminal", "Alacritty"]
        );
    }

    #[test]
    fn the_bonus_grows_with_usage_up_to_its_maximum() {
        assert_eq!(usage_bonus(0.), 0);
        assert_eq!(usage_bonus(-1.), 0);
        assert_eq!(usage_bonus(f64::NAN), 0);
        assert_eq!(usage_bonus(HALF_BONUS_USAGE), 12);
        assert!(usage_bonus(20.) > usage_bonus(5.));
        assert_eq!(usage_bonus(f64::INFINITY), MAX_USAGE_BONUS as u32);
    }
}
