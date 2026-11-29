//! Hermit's changelog, made from the commits' Conventional Commits titles.
//!
//! Pull requests are squashed into one commit titled as the pull request, so each
//! change is a pull request: `feat: search files`, `fix(tray): keep the icon`, or
//! `feat!: …` for a breaking change.

use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};

use crate::version::{Bump, Channel, Version};

/// What a commit's title starts with, as Conventional Commits names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeType {
    Feat,
    Fix,
    Perf,
    Refactor,
    Docs,
    Style,
    Test,
    Build,
    Ci,
    Chore,
    Revert,
}

impl ChangeType {
    pub const ALL: [ChangeType; 11] = [
        ChangeType::Feat,
        ChangeType::Fix,
        ChangeType::Perf,
        ChangeType::Refactor,
        ChangeType::Docs,
        ChangeType::Style,
        ChangeType::Test,
        ChangeType::Build,
        ChangeType::Ci,
        ChangeType::Chore,
        ChangeType::Revert,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ChangeType::Feat => "feat",
            ChangeType::Fix => "fix",
            ChangeType::Perf => "perf",
            ChangeType::Refactor => "refactor",
            ChangeType::Docs => "docs",
            ChangeType::Style => "style",
            ChangeType::Test => "test",
            ChangeType::Build => "build",
            ChangeType::Ci => "ci",
            ChangeType::Chore => "chore",
            ChangeType::Revert => "revert",
        }
    }

    /// What users notice: something new, fixed or faster. The release notes list
    /// every change.
    pub fn is_user_facing(self) -> bool {
        matches!(self, ChangeType::Feat | ChangeType::Fix | ChangeType::Perf)
    }
}

/// A title's parts: `fix(tray)!: keep the icon`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Title {
    pub kind: ChangeType,
    pub scope: Option<String>,
    pub breaking: bool,
    pub description: String,
}

/// Why a title is not a Conventional Commits title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleError(String);

impl fmt::Display for TitleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TitleError {}

/// Reads a title as `<type>(<optional scope>)<optional !>: <description>`.
pub fn parse_title(title: &str) -> Result<Title, TitleError> {
    let title = title.trim();
    let malformed = || {
        TitleError(format!(
            "{title:?} is not \"<type>: <description>\", like \"feat: search files\" or \"fix(tray): …\""
        ))
    };

    let (head, description) = title.split_once(": ").ok_or_else(malformed)?;
    if description.starts_with(char::is_whitespace) || description.trim().is_empty() {
        return Err(malformed());
    }
    let (head, breaking) = match head.strip_suffix('!') {
        Some(head) => (head, true),
        None => (head, false),
    };
    let (name, scope) = match head.split_once('(') {
        Some((name, rest)) => {
            let scope = rest.strip_suffix(')').ok_or_else(malformed)?;
            let valid = !scope.is_empty()
                && !scope.contains(|c: char| c.is_whitespace() || c == '(' || c == ')');
            if !valid {
                return Err(malformed());
            }
            (name, Some(scope.to_owned()))
        }
        None => (head, None),
    };
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err(malformed());
    }
    let kind = ChangeType::ALL
        .into_iter()
        .find(|kind| kind.as_str() == name)
        .ok_or_else(|| {
            let names: Vec<_> = ChangeType::ALL.iter().map(|kind| kind.as_str()).collect();
            TitleError(format!("{name:?} is not one of {}", names.join(", ")))
        })?;

    Ok(Title {
        kind,
        scope,
        breaking,
        description: description.to_owned(),
    })
}

/// One change: a commit with a Conventional Commits title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    #[serde(rename = "type")]
    pub kind: ChangeType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Marked `!` after its type, or with a `BREAKING CHANGE:` footer.
    pub breaking: bool,
    /// The title after its type, without the pull request's number.
    pub description: String,
    /// A `Changelog:` line in the commit's message, telling users more than the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    pub commit: String,
}

/// What a version changed since the one before it on its channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionChanges {
    pub version: String,
    /// When it was built, as YYYY-MM-DD.
    pub date: String,
    pub changes: Vec<Change>,
}

/// Every version's changes, the newest first. Each build adds its own to the last
/// build's, and publishes the result as `changelog.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changelog {
    pub versions: Vec<VersionChanges>,
}

/// The format `git log` is asked for, which [`parse_log`] reads.
pub const LOG_FORMAT: &str = "%H%x1f%B%x1e";

/// The changes in `git log --format=LOG_FORMAT`'s output; commits with other titles
/// are left out.
pub fn parse_log(output: &str) -> Vec<Change> {
    output
        .split('\x1e')
        .map(str::trim)
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let (commit, message) = record.split_once('\x1f').unwrap_or((record, ""));
            parse_commit(commit, message)
        })
        .collect()
}

/// The change a commit makes, if its title is a Conventional Commits title.
pub fn parse_commit(commit: &str, message: &str) -> Option<Change> {
    let message = message.trim();
    let (title, body) = message.split_once('\n').unwrap_or((message, ""));
    let (title, pr) = split_pull_request(title.trim_end());
    let title = parse_title(title).ok()?;

    let detail = body.lines().find_map(|line| {
        let detail = line.strip_prefix("Changelog:")?.trim();
        (!detail.is_empty()).then(|| detail.to_owned())
    });
    let breaking_footer = body
        .lines()
        .any(|line| line.starts_with("BREAKING CHANGE:") || line.starts_with("BREAKING-CHANGE:"));

    Some(Change {
        kind: title.kind,
        scope: title.scope,
        breaking: title.breaking || breaking_footer,
        description: title.description,
        detail,
        pr,
        commit: commit.to_owned(),
    })
}

/// Splits off the ` (#12)` GitHub adds to a squashed pull request's title.
fn split_pull_request(title: &str) -> (&str, Option<u64>) {
    let parsed = title.strip_suffix(')').and_then(|rest| {
        let (title, number) = rest.rsplit_once("(#")?;
        let number = number.parse().ok()?;
        let title = title.strip_suffix(|c: char| c.is_whitespace())?;
        Some((title.trim_end(), Some(number)))
    });
    parsed.unwrap_or((title, None))
}

/// The changelog with a version's changes added, replacing any it had for that
/// version, keeping the newest `keep` versions.
pub fn add_version(changelog: Changelog, version: VersionChanges, keep: usize) -> Changelog {
    let mut versions = changelog.versions;
    versions.retain(|existing| existing.version != version.version);
    versions.push(version);
    // Newest first; an entry whose version does not parse sorts last.
    versions.sort_by(|a, b| {
        let (a, b) = (a.version.parse::<Version>(), b.version.parse::<Version>());
        match (a, b) {
            (Ok(a), Ok(b)) => b.cmp(&a),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            (Err(_), Err(_)) => std::cmp::Ordering::Equal,
        }
    });
    versions.truncate(keep);
    Changelog { versions }
}

/// What a release after these changes bumps: breaking changes the major, features
/// the minor, anything else the patch.
pub fn bump_for(changes: &[Change]) -> Bump {
    if changes.iter().any(|change| change.breaking) {
        Bump::Major
    } else if changes.iter().any(|change| change.kind == ChangeType::Feat) {
        Bump::Minor
    } else {
        Bump::Patch
    }
}

/// The versions the tags name, leaving out tags that name none.
fn tagged_versions<'a>(tags: impl IntoIterator<Item = &'a str>) -> impl Iterator<Item = Version> {
    tags.into_iter().filter_map(Version::from_tag)
}

/// The tag a version's changes are counted from: the version before it on its
/// channel. For a nightly, the last nightly; for a release, the release before it,
/// leaving out pre-releases (`1.3.0`'s changes are since `1.2.3`, not since
/// `1.3.0-rc.1`); for another pre-release, the version before it, pre-release or not.
/// None for the first.
pub fn previous_tag<'a>(
    version: &Version,
    tags: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    let channel = version.channel();
    tagged_versions(tags)
        .filter(|candidate| {
            candidate < version
                && candidate.channel() == channel
                && (version.is_prerelease() || !candidate.is_prerelease())
        })
        .max()
        .map(|candidate| candidate.tag())
}

/// The newest release, leaving out pre-releases; releases bump from it.
pub fn last_release<'a>(tags: impl IntoIterator<Item = &'a str>) -> Option<Version> {
    tagged_versions(tags)
        .filter(|version| !version.is_prerelease())
        .max()
}

/// The newest version out, leaving out nightlies; the next nightly follows it.
pub fn last_non_nightly<'a>(tags: impl IntoIterator<Item = &'a str>) -> Option<Version> {
    tagged_versions(tags)
        .filter(|version| version.channel() == Channel::Release)
        .max()
}

/// The nightlies' tags past the newest `keep`, to delete with their releases.
pub fn stale_nightlies<'a>(tags: impl IntoIterator<Item = &'a str>, keep: usize) -> Vec<String> {
    let mut nightlies: Vec<_> = tagged_versions(tags)
        .filter(|version| version.channel() == Channel::Nightly)
        .collect();
    nightlies.sort_by(|a, b| b.cmp(a));
    nightlies
        .into_iter()
        .skip(keep)
        .map(|version| version.tag())
        .collect()
}

/// The changes as Markdown for the release's notes on GitHub: every type, grouped.
pub fn release_notes(changes: &[Change]) -> String {
    if changes.is_empty() {
        return "Nothing changed since the last build.".to_owned();
    }
    type Belongs = fn(&Change) -> bool;
    let sections: [(&str, Belongs); 5] = [
        ("⚠️ Breaking changes", |change| change.breaking),
        ("New", |change| change.kind == ChangeType::Feat),
        ("Fixes", |change| change.kind == ChangeType::Fix),
        ("Performance", |change| change.kind == ChangeType::Perf),
        ("Other changes", |_| true),
    ];

    let mut listed = vec![false; changes.len()];
    let mut notes = String::new();
    for (heading, belongs) in sections {
        let other = heading == "Other changes";
        let mut items = String::new();
        for (change, listed) in changes.iter().zip(&mut listed) {
            if !*listed && belongs(change) {
                *listed = true;
                write_note(&mut items, change, other);
            }
        }
        if !items.is_empty() {
            if !notes.is_empty() {
                notes.push('\n');
            }
            // Writing to a String cannot fail.
            let _ = write!(notes, "### {heading}\n\n{items}");
        }
    }
    notes.trim_end().to_owned()
}

fn write_note(out: &mut String, change: &Change, with_type: bool) {
    out.push_str("- ");
    if let Some(scope) = &change.scope {
        let _ = write!(out, "**{scope}:** ");
    }
    if with_type {
        let _ = write!(out, "{}: {}", change.kind.as_str(), change.description);
    } else {
        out.push_str(&capitalize(&change.description));
    }
    if let Some(pr) = change.pr {
        let _ = write!(out, " (#{pr})");
    }
    if let Some(detail) = &change.detail {
        let _ = write!(out, "\n  {detail}");
    }
    out.push('\n');
}

/// The description as a sentence starts: titles are written `feat: search files`.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(kind: ChangeType, description: &str) -> Change {
        Change {
            kind,
            scope: None,
            breaking: false,
            description: description.to_owned(),
            detail: None,
            pr: None,
            commit: "abc".to_owned(),
        }
    }

    fn at(version: &str) -> VersionChanges {
        VersionChanges {
            version: version.to_owned(),
            date: "2026-11-29".to_owned(),
            changes: Vec::new(),
        }
    }

    fn v(text: &str) -> Version {
        text.parse().expect("a valid version")
    }

    #[test]
    fn titles_have_a_type_an_optional_scope_and_a_description() {
        assert_eq!(
            parse_title("feat: search files"),
            Ok(Title {
                kind: ChangeType::Feat,
                scope: None,
                breaking: false,
                description: "search files".to_owned(),
            })
        );
        assert_eq!(
            parse_title("fix(tray)!: keep the icon"),
            Ok(Title {
                kind: ChangeType::Fix,
                scope: Some("tray".to_owned()),
                breaking: true,
                description: "keep the icon".to_owned(),
            })
        );
    }

    #[test]
    fn other_titles_are_refused() {
        for title in [
            "Add application search",
            "feat:search files",
            "feat: ",
            "feat:  search",
            "Feat: search files",
            "feature: search files",
            "feat(): search files",
            "feat(a b): search files",
        ] {
            assert!(parse_title(title).is_err(), "{title}");
        }
    }

    #[test]
    fn commits_are_read_with_their_pull_request_and_footers() {
        let message = "feat(search): search files (#74)\n\nMore.\n\nChangelog: Type a path to find a file.\nBREAKING CHANGE: the hotkey moved";
        let change = parse_commit("abc", message).expect("a change");
        assert_eq!(change.kind, ChangeType::Feat);
        assert_eq!(change.scope.as_deref(), Some("search"));
        assert_eq!(change.description, "search files");
        assert_eq!(change.pr, Some(74));
        assert_eq!(
            change.detail.as_deref(),
            Some("Type a path to find a file.")
        );
        assert!(change.breaking);
    }

    #[test]
    fn commits_with_other_titles_are_left_out() {
        let log =
            "a\x1ffeat: one (#1)\n\x1e\nb\x1fAdd application search (#6)\n\x1e\nc\x1ffix: two\x1e";
        let changes = parse_log(log);
        let descriptions: Vec<_> = changes.iter().map(|c| c.description.as_str()).collect();
        assert_eq!(descriptions, ["one", "two"]);
        assert_eq!(changes[0].pr, Some(1));
        assert_eq!(changes[1].pr, None);
    }

    #[test]
    fn bumps_follow_the_biggest_change() {
        let fix = change(ChangeType::Fix, "a");
        let feat = change(ChangeType::Feat, "b");
        let breaking = Change {
            breaking: true,
            ..change(ChangeType::Refactor, "c")
        };
        assert_eq!(bump_for(&[]), Bump::Patch);
        assert_eq!(bump_for(std::slice::from_ref(&fix)), Bump::Patch);
        assert_eq!(bump_for(&[fix.clone(), feat.clone()]), Bump::Minor);
        assert_eq!(bump_for(&[fix, feat, breaking]), Bump::Major);
    }

    #[test]
    fn previous_tags_stay_on_their_channel() {
        let tags = [
            "v1.2.3",
            "v1.2.4-nightly100",
            "v1.2.4-nightly200",
            "v1.3.0-rc.1",
            "nightly",
            "v1.3.0",
        ];
        assert_eq!(
            previous_tag(&v("1.3.1-nightly300"), tags).as_deref(),
            Some("v1.2.4-nightly200")
        );
        assert_eq!(previous_tag(&v("1.3.0"), tags).as_deref(), Some("v1.2.3"));
        assert_eq!(previous_tag(&v("1.4.0"), tags).as_deref(), Some("v1.3.0"));
        assert_eq!(
            previous_tag(&v("1.3.0-rc.2"), tags).as_deref(),
            Some("v1.3.0-rc.1")
        );
        assert_eq!(previous_tag(&v("1.2.3"), tags), None);
    }

    #[test]
    fn finds_the_versions_to_build_after() {
        let tags = ["v1.2.3", "v1.3.0-rc.1", "v1.3.0-nightly100", "v0.9.0"];
        assert_eq!(last_release(tags), Some(v("1.2.3")));
        assert_eq!(last_non_nightly(tags), Some(v("1.3.0-rc.1")));
        assert_eq!(last_release(["v1.0.0-nightly1"]), None);
    }

    #[test]
    fn stale_nightlies_are_past_the_newest_kept() {
        let tags = [
            "v1.0.0",
            "v1.0.1-nightly1",
            "v1.0.1-nightly3",
            "v1.0.1-nightly2",
        ];
        assert_eq!(stale_nightlies(tags, 2), ["v1.0.1-nightly1"]);
        assert!(stale_nightlies(tags, 3).is_empty());
    }

    #[test]
    fn versions_are_added_newest_first() {
        let changelog = Changelog {
            versions: vec![at("1.0.0"), at("0.9.0")],
        };
        let added = add_version(changelog, at("1.1.0"), 2);
        let versions: Vec<_> = added.versions.iter().map(|v| v.version.as_str()).collect();
        assert_eq!(versions, ["1.1.0", "1.0.0"]);
    }

    #[test]
    fn a_rebuilt_version_replaces_its_entry() {
        let mut rebuilt = at("1.0.0");
        rebuilt.date = "2026-12-01".to_owned();
        let added = add_version(
            Changelog {
                versions: vec![at("1.0.0")],
            },
            rebuilt,
            usize::MAX,
        );
        assert_eq!(added.versions.len(), 1);
        assert_eq!(added.versions[0].date, "2026-12-01");
    }

    #[test]
    fn changelogs_round_trip_as_json() {
        let changelog = Changelog {
            versions: vec![VersionChanges {
                changes: vec![Change {
                    pr: Some(7),
                    ..change(ChangeType::Ci, "build installers")
                }],
                ..at("1.0.0")
            }],
        };
        let json = serde_json::to_string(&changelog).expect("serializable");
        assert!(json.contains(r#""type":"ci""#), "{json}");
        assert!(!json.contains("scope"), "{json}");
        assert_eq!(
            serde_json::from_str::<Changelog>(&json).ok(),
            Some(changelog)
        );
    }

    #[test]
    fn notes_group_changes_by_kind() {
        let changes = [
            Change {
                pr: Some(3),
                ..change(ChangeType::Fix, "keep the icon")
            },
            Change {
                scope: Some("search".to_owned()),
                detail: Some("Type a path.".to_owned()),
                ..change(ChangeType::Feat, "search files")
            },
            change(ChangeType::Ci, "build installers"),
            Change {
                breaking: true,
                ..change(ChangeType::Feat, "move the hotkey")
            },
        ];
        assert_eq!(
            release_notes(&changes),
            "### ⚠️ Breaking changes\n\n\
             - Move the hotkey\n\n\
             ### New\n\n\
             - **search:** Search files\n  Type a path.\n\n\
             ### Fixes\n\n\
             - Keep the icon (#3)\n\n\
             ### Other changes\n\n\
             - ci: build installers"
        );
        assert_eq!(release_notes(&[]), "Nothing changed since the last build.");
    }
}
