//! Arithmetic and conversions between units and currencies, by
//! [fend](https://github.com/printfn/fend).

use std::time::{Duration, Instant};

use fend_core::{Context, Interrupt};

/// How long working out a query may take before it is given up. It runs as
/// the user types, so a query such as `9^9^9` must not hold up the next key.
const TIME_LIMIT: Duration = Duration::from_millis(25);

/// The most decimal places an answer shows…
const MAX_DECIMALS: usize = 6;

/// … unless a number is so small that they would round it to nothing or
/// nearly: then it keeps this many significant digits, or
/// [`MONEY_SIGNIFICANT_DIGITS`] for money.
const SIGNIFICANT_DIGITS: usize = 3;
const MONEY_SIGNIFICANT_DIGITS: usize = 2;

/// Words that convert a quantity to another unit: `5 km in mi`.
const CONVERSION_KEYWORDS: &[&str] = &["to", "in", "as", "into"];

/// Words that turn a quantity into a calculation: `5 km in mi`, `10% of 200`.
const KEYWORDS: &[&str] = &["to", "in", "as", "into", "of", "mod", "per"];

/// Evaluates `query`, or `None` when it is not a calculation, it fails, or
/// the answer would only repeat it.
pub fn evaluate(query: &str, context: &Context) -> Option<String> {
    let query = query.trim();
    if !is_calculation(query) {
        return None;
    }
    let input = add_percentages(&temperature_units(query));
    // One budget for the whole query, however many calculations it takes.
    let deadline = Deadline::new();
    let mut result = fend_core::evaluate_preview_with_interrupt(&input, context, &deadline);
    // fend reads `C` and `F` as degrees; when that makes no sense, as in
    // `10 F to uF`, they may be coulombs and farads.
    if result.get_main_result().is_empty() && names_c_or_f(&input) {
        let mut electric = context.clone();
        electric.use_coulomb_and_farad();
        result = fend_core::evaluate_preview_with_interrupt(&input, &electric, &deadline);
    }
    let value = strip_approx(result.get_main_result());
    if value.is_empty() || squashed(value) == squashed(&input) {
        return None;
    }
    if let Some(percent) = value.strip_suffix('%')
        && !asks_for_percent(query)
    {
        // `12 * 7%` is 0.84, as in other calculators, rather than 84%.
        let fraction = fend_core::evaluate_preview_with_interrupt(
            &format!("{percent} / 100"),
            context,
            &deadline,
        );
        let fraction = strip_approx(fraction.get_main_result());
        return (!fraction.is_empty()).then(|| fraction.to_owned());
    }
    Some(value.to_owned())
}

/// Whether `query` asks for something to be worked out, rather than only
/// naming a number, a quantity or an app with a number in its name.
fn is_calculation(query: &str) -> bool {
    query.chars().any(|c| c.is_ascii_digit())
        && !is_dashed_number(query)
        && (query.contains(['+', '-', '*', '/', '^', '×', '÷', '%', '!', '('])
            || query.split_whitespace().any(|word| {
                KEYWORDS
                    .iter()
                    .any(|keyword| word.eq_ignore_ascii_case(keyword))
            }))
}

/// Whether `query` has a `C` or `F` on its own, after a number or not.
fn names_c_or_f(query: &str) -> bool {
    query.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word.trim_start_matches(|c: char| c.is_ascii_digit()),
            "C" | "F"
        )
    })
}

/// Whether `query` is digits joined by dashes, as a date (`2024-01-15`) or a
/// phone number (`555-1234`) is written, rather than a subtraction such as
/// `100-20`: more than one dash, a group with a leading zero, or groups all
/// of three digits or more.
fn is_dashed_number(query: &str) -> bool {
    if !query.contains('-') || !query.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return false;
    }
    let groups: Vec<&str> = query.split('-').collect();
    if groups.iter().any(|group| group.is_empty()) {
        return false;
    }
    groups.len() > 2
        || groups
            .iter()
            .any(|group| group.len() > 1 && group.starts_with('0'))
        || groups.iter().all(|group| group.len() >= 3)
}

/// Lets the user write temperatures in lowercase: in fend, `c` is the speed
/// of light and `f` a femto-something. In a conversion, a lone lowercase `c`
/// or `f` after a number or a conversion keyword (`30c to f`) becomes `°C` or
/// `°F`. fend already reads uppercase `C` and `F` as temperatures, unless
/// they are coulombs or farads, as in `10 F to uF`.
fn temperature_units(query: &str) -> String {
    let is_conversion = query.split_whitespace().any(|word| {
        CONVERSION_KEYWORDS
            .iter()
            .any(|keyword| word.eq_ignore_ascii_case(keyword))
    });
    if !is_conversion {
        return query.to_owned();
    }
    let mut out = String::with_capacity(query.len() + 4);
    let mut previous_word = "";
    let mut rest = query;
    while let Some(c) = rest.chars().next() {
        if !c.is_alphabetic() {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let end = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        let word = &rest[..end];
        let after_number = out.trim_end().ends_with(|c: char| c.is_ascii_digit());
        let after_keyword = CONVERSION_KEYWORDS
            .iter()
            .any(|keyword| previous_word.eq_ignore_ascii_case(keyword));
        match word {
            "c" | "f" if after_number || after_keyword => {
                out.push('°');
                out.push(c.to_ascii_uppercase());
            }
            _ => out.push_str(word),
        }
        previous_word = word;
        rest = &rest[end..];
    }
    out
}

/// Adds or takes away a percentage of what comes before it, as other
/// calculators do: `200 + 15%` is 230. fend reads it as 200.15.
fn add_percentages(query: &str) -> String {
    let Some(before) = query.trim_end().strip_suffix('%') else {
        return query.to_owned();
    };
    // The last `+` or `-`, but not one in an exponent, as in `1e-3`.
    let Some(operator_ix) = before.char_indices().rev().find_map(|(ix, c)| {
        let in_exponent = before[..ix].ends_with(['e', 'E'])
            && before[..ix - 1].ends_with(|c: char| c.is_ascii_digit());
        (matches!(c, '+' | '-') && !in_exponent).then_some(ix)
    }) else {
        return query.to_owned();
    };
    let (base, percentage) = (
        before[..operator_ix].trim(),
        before[operator_ix + 1..].trim(),
    );
    let is_number =
        !percentage.is_empty() && percentage.chars().all(|c| c.is_ascii_digit() || c == '.');
    // `5 - -3%` and `-3%` have no base to take a percentage of.
    if !is_number || base.is_empty() || base.ends_with(['+', '-', '*', '/', '^', '(']) {
        return query.to_owned();
    }
    let operator = &before[operator_ix..=operator_ix];
    format!("({base}) * (1 {operator} {percentage} / 100)")
}

/// Whether the query converts to a percentage, so a result in percent is
/// what was asked for.
fn asks_for_percent(query: &str) -> bool {
    let query = query.to_ascii_lowercase();
    ["to", "in", "as"].iter().any(|keyword| {
        ["%", "percent"]
            .iter()
            .any(|unit| squashed(&query).ends_with(&format!("{keyword}{unit}")))
    })
}

/// fend marks inexact results; the answer is rounded anyway.
fn strip_approx(result: &str) -> &str {
    result.strip_prefix("approx. ").unwrap_or(result).trim()
}

/// Lowercase and without whitespace, to tell whether an answer only repeats
/// its question: `5km` is answered with `5 km`.
fn squashed(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Rounds every number in `text` to at most [`MAX_DECIMALS`] places, or to
/// `places` when given, as for money, padded with zeros. A number too small
/// for that keeps its first significant digits instead: `0.000000001 m`, not
/// `0 m`.
pub fn round_numbers(text: &str, places: Option<usize>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let start = rest
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(rest.len());
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if rest.is_empty() {
            break;
        }
        let mut end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        // A fraction, but not a full stop after a number.
        if rest[end..].starts_with('.') && rest[end + 1..].starts_with(|c: char| c.is_ascii_digit())
        {
            end += 1 + rest[end + 1..]
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len() - end - 1);
        }
        out.push_str(&round_number(&rest[..end], places));
        rest = &rest[end..];
    }
    out
}

/// Rounds a number written as digits with an optional fraction, half up.
fn round_number(number: &str, places: Option<usize>) -> String {
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let significant = match places {
        Some(_) => MONEY_SIGNIFICANT_DIGITS,
        None => SIGNIFICANT_DIGITS,
    };
    let leading_zeros = if whole.bytes().all(|digit| digit == b'0') {
        fraction.bytes().take_while(|digit| *digit == b'0').count()
    } else {
        0
    };
    let max = places
        .unwrap_or(MAX_DECIMALS)
        .max(leading_zeros + significant);
    let mut digits: Vec<u8> = whole.bytes().chain(fraction.bytes()).collect();
    let mut whole_len = whole.len();
    if fraction.len() > max {
        let round_up = digits[whole_len + max] >= b'5';
        digits.truncate(whole_len + max);
        if round_up {
            let mut ix = digits.len();
            loop {
                if ix == 0 {
                    digits.insert(0, b'1');
                    whole_len += 1;
                    break;
                }
                ix -= 1;
                if digits[ix] == b'9' {
                    digits[ix] = b'0';
                } else {
                    digits[ix] += 1;
                    break;
                }
            }
        }
    }
    let (whole, fraction) = digits.split_at(whole_len);
    let mut fraction = String::from_utf8_lossy(fraction).into_owned();
    let places = places.unwrap_or(0);
    fraction.truncate(fraction.trim_end_matches('0').len().max(places));
    while fraction.len() < places {
        fraction.push('0');
    }
    let whole = String::from_utf8_lossy(whole);
    if fraction.is_empty() {
        whole.into_owned()
    } else {
        format!("{whole}.{fraction}")
    }
}

/// Stops a calculation once it has run for [`TIME_LIMIT`].
struct Deadline(Instant);

impl Deadline {
    fn new() -> Self {
        Self(Instant::now() + TIME_LIMIT)
    }
}

impl Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One euro is worth 1.05 dollars, 0.85 pounds or 160 yen.
    struct Rates;

    impl fend_core::ExchangeRateFnV2 for Rates {
        fn relative_to_base_currency(
            &self,
            currency: &str,
            _: &fend_core::ExchangeRateFnV2Options,
        ) -> Result<f64, Box<dyn std::error::Error + Send + Sync>> {
            match currency {
                "EUR" => Ok(1.),
                "USD" => Ok(1.05),
                "GBP" => Ok(0.85),
                "JPY" => Ok(160.),
                _ => Err("unknown currency".into()),
            }
        }
    }

    fn eval(query: &str) -> Option<String> {
        let mut context = Context::new();
        context.set_exchange_rate_handler_v2(Rates);
        evaluate(query, &context).map(|value| round_numbers(&value, None))
    }

    #[test]
    fn works_out_arithmetic() {
        assert_eq!(eval("2+2").as_deref(), Some("4"));
        assert_eq!(eval("2 * (3 + 4)").as_deref(), Some("14"));
        assert_eq!(eval("100-20").as_deref(), Some("80"));
        assert_eq!(eval("1/3").as_deref(), Some("0.333333"));
        assert_eq!(eval("2^64").as_deref(), Some("18446744073709551616"));
        assert_eq!(eval("sqrt(2)").as_deref(), Some("1.414214"));
    }

    #[test]
    fn works_out_percentages_like_other_calculators() {
        assert_eq!(eval("12*7%").as_deref(), Some("0.84"));
        assert_eq!(eval("10% of 200").as_deref(), Some("20"));
        assert_eq!(eval("200 + 15%").as_deref(), Some("230"));
        assert_eq!(eval("200 - 10%").as_deref(), Some("180"));
        // The `-` of an exponent is no subtraction.
        assert_eq!(eval("1e-3%").as_deref(), Some("0.00001"));
        assert_eq!(eval("0.25 to %").as_deref(), Some("25%"));
    }

    #[test]
    fn converts_units() {
        assert_eq!(eval("5 km in mi").as_deref(), Some("3.106856 mi"));
        assert_eq!(eval("1 inch to cm").as_deref(), Some("2.54 cm"));
        assert_eq!(eval("3 weeks in days").as_deref(), Some("21 days"));
        assert_eq!(eval("5 GB to MB").as_deref(), Some("5000 MB"));
        assert_eq!(eval("100 km/h to mph").as_deref(), Some("62.137119 mph"));
    }

    #[test]
    fn converts_temperatures_written_in_lowercase() {
        assert_eq!(eval("30c to f").as_deref(), Some("86 °F"));
        assert_eq!(eval("86 F in C").as_deref(), Some("30 °C"));
        // Uppercase, they may be coulombs and farads too.
        assert_eq!(eval("10 F to uF").as_deref(), Some("10000000 uF"));
        assert!(eval("1 C to mAh").is_some());
        // Without a conversion, `c` stays the speed of light.
        assert_ne!(eval("2 * 3 c").as_deref(), Some("6 °C"));
    }

    #[test]
    fn converts_currencies() {
        assert_eq!(eval("100 eur in usd").as_deref(), Some("105 USD"));
        assert_eq!(eval("$100 to eur").as_deref(), Some("95.238095 EUR"));
        assert_eq!(eval("$20 to gbp").as_deref(), Some("16.190476 GBP"));
    }

    #[test]
    fn ignores_what_is_not_a_calculation() {
        for query in [
            "",
            "firefox",
            "7zip",
            "1password",
            "office 2019",
            "2048",
            "5 km",
            "5km",
            "3d",
            "pi",
            "2024-01-15",
            "555-1234",
            "06-12345678",
            "a",
            "1/0",
            "9^9^9^9",
        ] {
            assert_eq!(eval(query), None, "{query}");
        }
    }

    #[test]
    fn rounds_numbers() {
        assert_eq!(
            round_numbers("approx 3.1068559612 mi", None),
            "approx 3.106856 mi"
        );
        assert_eq!(round_numbers("9.9999999", None), "10");
        assert_eq!(round_numbers("0.1000", None), "0.1");
        assert_eq!(round_numbers("16.6 GBP", Some(2)), "16.60 GBP");
        assert_eq!(round_numbers("95.238095239 EUR", Some(2)), "95.24 EUR");
        assert_eq!(round_numbers("100 EUR", Some(2)), "100.00 EUR");
        assert_eq!(round_numbers("36 km / h", None), "36 km / h");
    }

    #[test]
    fn keeps_small_numbers_from_rounding_to_nothing() {
        assert_eq!(round_numbers("0.000000001 m", None), "0.000000001 m");
        assert_eq!(round_numbers("0.0000003333", None), "0.000000333");
        assert_eq!(round_numbers("0.0012345678", None), "0.001235");
        assert_eq!(round_numbers("0.0000551234 EUR", Some(2)), "0.000055 EUR");
        assert_eq!(round_numbers("0.0123 EUR", Some(2)), "0.012 EUR");
        assert_eq!(round_numbers("0.5 EUR", Some(2)), "0.50 EUR");
        assert_eq!(eval("1 nm in m").as_deref(), Some("0.000000001 m"));
        assert_eq!(eval("1/3000000").as_deref(), Some("0.000000333"));
    }
}
