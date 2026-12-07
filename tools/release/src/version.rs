//! Hermit's versions, as the release workflow makes them.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

/// A semantic version without build metadata: `1.2.3`, or with a pre-release part
/// that starts with a letter, like `1.3.0-rc.1` or a nightly's `1.2.4-nightly29853462`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// The pre-release part's dot-separated identifiers; empty for a release.
    pub pre: Vec<String>,
}

/// A nightly updates to the next nightly, a release to the next release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Nightly,
    Release,
}

/// Which part of the version a release bumps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bump {
    Major,
    Minor,
    Patch,
}

impl fmt::Display for Bump {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Bump::Major => "major",
            Bump::Minor => "minor",
            Bump::Patch => "patch",
        })
    }
}

impl Version {
    pub const ZERO: Version = Version {
        major: 0,
        minor: 0,
        patch: 0,
        pre: Vec::new(),
    };

    /// A nightly's pre-release part is `nightly` and when it was built, in minutes.
    pub fn channel(&self) -> Channel {
        if self.pre.iter().any(|part| is_nightly_identifier(part)) {
            Channel::Nightly
        } else {
            Channel::Release
        }
    }

    /// Whether it is a pre-release, like a nightly or `1.3.0-beta.1`.
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }

    /// The release this one leads up to, without its pre-release part.
    pub fn core(&self) -> Version {
        Version {
            pre: Vec::new(),
            ..self.clone()
        }
    }

    /// The release after this one: `1.2.3` bumps to `1.2.4`, `1.3.0` or `2.0.0`.
    pub fn bump(&self, bump: Bump) -> Version {
        let (major, minor, patch) = match bump {
            Bump::Major => (self.major + 1, 0, 0),
            Bump::Minor => (self.major, self.minor + 1, 0),
            Bump::Patch => (self.major, self.minor, self.patch + 1),
        };
        Version {
            major,
            minor,
            patch,
            pre: Vec::new(),
        }
    }

    /// The nightly built `minutes` after 1970, after the newest version out, `last`:
    /// after `1.2.3` comes `1.2.4-nightly…`, and after `1.3.0-rc.1`, `1.3.0-nightly…`.
    ///
    /// The minutes have 8 digits until 2160, so nightlies sort as they were built
    /// both as text and by semver and pacman's rules.
    pub fn nightly(last: &Version, minutes: u64) -> Version {
        let base = if last.is_prerelease() {
            last.core()
        } else {
            last.bump(Bump::Patch)
        };
        Version {
            pre: vec![format!("nightly{minutes}")],
            ..base
        }
    }

    /// The version a `v<version>` tag names, if it names one.
    pub fn from_tag(tag: &str) -> Option<Version> {
        tag.strip_prefix('v')?.parse().ok()
    }

    /// The tag that names this version.
    pub fn tag(&self) -> String {
        format!("v{self}")
    }
}

fn is_nightly_identifier(part: &str) -> bool {
    part.strip_prefix("nightly")
        .is_some_and(|minutes| !minutes.is_empty() && minutes.bytes().all(|b| b.is_ascii_digit()))
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

/// Why a string is not a [`Version`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseVersionError(String);

impl fmt::Display for ParseVersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} is not <major>.<minor>.<patch>, with an optional pre-release part starting with a letter",
            self.0
        )
    }
}

impl std::error::Error for ParseVersionError {}

impl FromStr for Version {
    type Err = ParseVersionError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || ParseVersionError(text.to_owned());
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };

        let mut numbers = core.split('.').map(parse_number);
        let (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) = (
            numbers.next(),
            numbers.next(),
            numbers.next(),
            numbers.next(),
        ) else {
            return Err(error());
        };

        let pre: Vec<String> = match pre {
            None => Vec::new(),
            Some(pre) => pre.split('.').map(str::to_owned).collect(),
        };
        let valid_pre = pre.iter().all(|part| is_identifier(part))
            && pre
                .first()
                .is_none_or(|first| first.starts_with(|c: char| c.is_ascii_alphabetic()));
        if !valid_pre {
            return Err(error());
        }

        Ok(Version {
            major,
            minor,
            patch,
            pre,
        })
    }
}

/// A number without leading zeros, as semver writes them.
fn parse_number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let leading_zero = text.len() > 1 && text.starts_with('0');
    if digits && !leading_zero {
        text.parse().ok()
    } else {
        None
    }
}

fn is_identifier(part: &str) -> bool {
    let allowed = !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let numeric = part.bytes().all(|b| b.is_ascii_digit());
    allowed && !(numeric && part.len() > 1 && part.starts_with('0'))
}

impl Ord for Version {
    /// Semver's precedence: a pre-release comes before its release, and pre-release
    /// identifiers compare as numbers when they are, which come before words.
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    let pairs = self.pre.iter().zip(&other.pre);
                    pairs
                        .map(|(a, b)| compare_identifiers(a, b))
                        .find(|order| order.is_ne())
                        .unwrap_or_else(|| self.pre.len().cmp(&other.pre.len()))
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_identifiers(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        text.parse().expect("a valid version")
    }

    #[test]
    fn parses_releases_and_prereleases() {
        assert_eq!(v("1.2.3").to_string(), "1.2.3");
        assert_eq!(v("1.3.0-rc.1").pre, ["rc", "1"]);
        assert_eq!(
            v("1.2.4-nightly29853462").to_string(),
            "1.2.4-nightly29853462"
        );
    }

    #[test]
    fn refuses_other_versions() {
        for text in [
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.2.3-",
            "1.2.3-1",
            "1.2.3-rc..1",
            "1.2.3+build",
            "v1.2.3",
            "1.2.3-rc.01",
        ] {
            assert!(text.parse::<Version>().is_err(), "{text}");
        }
    }

    #[test]
    fn sorts_by_semver_precedence() {
        let mut versions = [
            "1.3.0",
            "1.3.0-rc.2",
            "1.2.3",
            "1.3.0-rc.10",
            "1.3.0-nightly29853462",
            "1.3.0-beta",
            "1.3.0-rc",
        ]
        .map(v);
        versions.sort();
        assert_eq!(
            versions.map(|version| version.to_string()),
            [
                "1.2.3",
                "1.3.0-beta",
                "1.3.0-nightly29853462",
                "1.3.0-rc",
                "1.3.0-rc.2",
                "1.3.0-rc.10",
                "1.3.0",
            ]
        );
    }

    #[test]
    fn tells_nightlies_from_releases() {
        assert_eq!(v("1.2.4-nightly29853462").channel(), Channel::Nightly);
        assert_eq!(v("1.2.4").channel(), Channel::Release);
        assert_eq!(v("1.2.4-rc.1").channel(), Channel::Release);
        assert_eq!(v("1.2.4-nightly").channel(), Channel::Release);
    }

    #[test]
    fn bumps_each_part() {
        assert_eq!(v("1.2.3").bump(Bump::Patch), v("1.2.4"));
        assert_eq!(v("1.2.3").bump(Bump::Minor), v("1.3.0"));
        assert_eq!(v("1.2.3").bump(Bump::Major), v("2.0.0"));
    }

    #[test]
    fn nightlies_follow_the_newest_version_out() {
        assert_eq!(Version::nightly(&v("1.2.3"), 42), v("1.2.4-nightly42"));
        assert_eq!(Version::nightly(&v("1.3.0-rc.1"), 42), v("1.3.0-nightly42"));
        assert_eq!(Version::nightly(&Version::ZERO, 42), v("0.0.1-nightly42"));
    }

    #[test]
    fn reads_tags() {
        assert_eq!(Version::from_tag("v1.2.3"), Some(v("1.2.3")));
        assert_eq!(Version::from_tag("1.2.3"), None);
        assert_eq!(Version::from_tag("nightly"), None);
        assert_eq!(v("1.2.3").tag(), "v1.2.3");
    }
}
