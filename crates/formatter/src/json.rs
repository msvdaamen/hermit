//! Formatting JSON.

use anyhow::ensure;
use serde::de::IgnoredAny;

use crate::Format;

pub(crate) const FORMAT: Format = Format {
    name: "JSON",
    is_likely,
    format,
};

const INDENT: &str = "  ";

/// How deep arrays and objects may nest, the same as `serde_json` allows.
/// Every level indents its lines further, so a small text that nests without
/// end would fill the memory.
const MAX_DEPTH: usize = 128;

/// Arrays and objects only: a lone word or number may be valid JSON too, but
/// is hardly ever meant as it.
fn is_likely(text: &str) -> bool {
    text.trim_start().starts_with(['{', '['])
}

/// Puts every member and element of the JSON in `text` on a line of its own.
///
/// Only the space between tokens changes. The values are not parsed and
/// written again, which would round long numbers and drop repeated keys.
fn format(text: &str) -> anyhow::Result<String> {
    serde_json::from_str::<IgnoredAny>(text)?;

    // From here on the text is known to be valid.
    let mut formatted = String::with_capacity(text.len() * 2);
    let mut depth = 0;
    let mut is_in_string = false;
    let mut is_escaped = false;
    // Whether the last token opened an array or object, which stays on one
    // line when nothing is in it.
    let mut has_just_opened = false;
    for character in text.chars() {
        if is_in_string {
            formatted.push(character);
            if is_escaped {
                is_escaped = false;
            } else if character == '\\' {
                is_escaped = true;
            } else if character == '"' {
                is_in_string = false;
            }
            continue;
        }
        if character.is_ascii_whitespace() {
            continue;
        }

        let closes = matches!(character, '}' | ']');
        if closes {
            depth -= 1;
        }
        if has_just_opened != closes {
            start_line(&mut formatted, depth);
        }
        has_just_opened = false;

        formatted.push(character);
        match character {
            '{' | '[' => {
                depth += 1;
                ensure!(
                    depth <= MAX_DEPTH,
                    "it nests more than {MAX_DEPTH} levels deep"
                );
                has_just_opened = true;
            }
            ',' => start_line(&mut formatted, depth),
            ':' => formatted.push(' '),
            '"' => is_in_string = true,
            _ => {}
        }
    }
    Ok(formatted)
}

fn start_line(formatted: &mut String, depth: usize) {
    formatted.push('\n');
    formatted.extend(std::iter::repeat_n(INDENT, depth));
}

#[cfg(test)]
mod tests {
    use super::{MAX_DEPTH, format, is_likely};

    #[test]
    fn members_and_elements_get_a_line_each() {
        assert_eq!(
            format(r#"{"name":"Hermit","tags":["fast",  1,null],"on":{"linux":true}}"#).unwrap(),
            r#"{
  "name": "Hermit",
  "tags": [
    "fast",
    1,
    null
  ],
  "on": {
    "linux": true
  }
}"#
        );
    }

    #[test]
    fn empty_arrays_and_objects_stay_on_one_line() {
        assert_eq!(format("[ {\n} , [ ] ]").unwrap(), "[\n  {},\n  []\n]");
        assert_eq!(format(" {} ").unwrap(), "{}");
    }

    #[test]
    fn strings_are_kept_as_they_are() {
        let text = r#"["{\"a\": [1,2]}","\\",", : ] é \u00e9"]"#;
        assert_eq!(
            format(text).unwrap(),
            "[\n  \"{\\\"a\\\": [1,2]}\",\n  \"\\\\\",\n  \", : ] é \\u00e9\"\n]"
        );
    }

    #[test]
    fn numbers_keys_and_their_order_are_kept() {
        assert_eq!(
            format(r#"{"b":12345678901234567890123,"a":1.10,"a":1e999}"#).unwrap(),
            "{\n  \"b\": 12345678901234567890123,\n  \"a\": 1.10,\n  \"a\": 1e999\n}"
        );
    }

    #[test]
    fn formatting_twice_changes_nothing() {
        let once = format(r#"{"a":[{},{"b":[1,[2]]}]}"#).unwrap();
        assert_eq!(format(&once).unwrap(), once);
    }

    #[test]
    fn invalid_json_is_refused_with_the_place() {
        for text in ["", "{", "{'a':1}", "[1,]", "{} {}", "[\"\n\"]", "hello"] {
            assert!(format(text).is_err(), "{text:?} is not valid");
        }
        let error = format("{\n  \"a\": 1\n  \"b\": 2\n}").unwrap_err();
        assert_eq!(error.to_string(), "expected `,` or `}` at line 3 column 3");
    }

    #[test]
    fn endless_nesting_is_refused() {
        let nested = |depth| "[".repeat(depth) + &"]".repeat(depth);
        assert!(format(&nested(MAX_DEPTH)).is_ok());
        assert!(format(&nested(MAX_DEPTH + 1)).is_err());
        assert!(format(&nested(1_000_000)).is_err());
    }

    #[test]
    fn only_arrays_and_objects_are_likely_json() {
        assert!(is_likely(" \n{\"a\": 1"));
        assert!(is_likely("[1]"));
        for text in ["", "hello", "42", "\"text\"", "true"] {
            assert!(!is_likely(text), "{text:?} is there by chance");
        }
    }
}
