//! What the release workflow (`.github/workflows/release.yml`) and the PR title
//! check ask of Hermit's versions and changelog. Run it with
//! `cargo run --quiet -p hermit-release -- <command>`.
//!
//! ```text
//! next <nightly|auto|patch|minor|major>
//!                           The version to build: a nightly after the newest version
//!                           out, or the last release bumped (auto: by the commits
//!                           since it; feat is minor, ! is major, the rest patch).
//! previous <version>        The tag the version's changes are counted from, if any.
//! stale <keep>              The nightlies' tags past the newest <keep>, to delete.
//! check-title <title>       Fails unless it is a Conventional Commits title.
//! generate --version <v> --date <YYYY-MM-DD> [--from <tag>] [--previous <changelog.json>]
//!          --out <changelog.json> --notes <notes.md>
//!                           Adds the version's changes since <from> to the last
//!                           build's changelog, and writes the version's release notes.
//! ```

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, bail, ensure};
use hermit_release::changelog::{self, Changelog, LOG_FORMAT, VersionChanges};
use hermit_release::version::{Bump, Channel, Version};

/// About three months of daily nightlies; every release is kept.
const NIGHTLIES_KEPT: usize = 100;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, args)) = args.split_first() else {
        bail!("no command given; see crates/release/src/main.rs");
    };

    match command.as_str() {
        "next" => {
            let [build] = args else {
                bail!("next takes one of nightly, auto, patch, minor or major");
            };
            println!("{}", next_version(build)?);
        }
        "previous" => {
            let [version] = args else {
                bail!("previous takes a version");
            };
            let version: Version = version.parse()?;
            let tags = tags()?;
            if let Some(tag) = changelog::previous_tag(&version, tags.iter().map(String::as_str)) {
                println!("{tag}");
            }
        }
        "stale" => {
            let [keep] = args else {
                bail!("stale takes how many nightlies to keep");
            };
            let keep: usize = keep
                .parse()
                .ok()
                .filter(|&keep| keep > 0)
                .with_context(|| format!("stale: {keep:?} is not a positive count"))?;
            let tags = tags()?;
            for tag in changelog::stale_nightlies(tags.iter().map(String::as_str), keep) {
                println!("{tag}");
            }
        }
        "check-title" => {
            changelog::parse_title(&args.join(" "))?;
        }
        "generate" => generate(args)?,
        _ => bail!("unknown command {command:?}; see crates/release/src/main.rs"),
    }
    Ok(())
}

fn next_version(build: &str) -> anyhow::Result<Version> {
    let tags = tags()?;
    let tags = || tags.iter().map(String::as_str);

    let bump = match build {
        "nightly" => {
            let last = changelog::last_non_nightly(tags()).unwrap_or(Version::ZERO);
            let minutes = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .context("the clock is before 1970")?
                .as_secs()
                / 60;
            return Ok(Version::nightly(&last, minutes));
        }
        "major" => Bump::Major,
        "minor" => Bump::Minor,
        "patch" => Bump::Patch,
        "auto" => {
            let last = changelog::last_release(tags());
            let bump =
                changelog::bump_for(&changes_since(last.as_ref().map(Version::tag).as_deref())?);
            eprintln!(
                "The commits since {} make it a {bump} release.",
                last.as_ref().map_or("the first".to_owned(), Version::tag)
            );
            bump
        }
        _ => bail!("{build:?} is not one of nightly, auto, patch, minor or major"),
    };
    let next = changelog::last_release(tags())
        .unwrap_or(Version::ZERO)
        .bump(bump);
    ensure!(
        !tags().any(|tag| tag == next.tag()),
        "{} is already tagged",
        next.tag()
    );
    Ok(next)
}

fn generate(args: &[String]) -> anyhow::Result<()> {
    let mut version = None;
    let mut date = None;
    let mut from = None;
    let mut previous = None;
    let mut out = None;
    let mut notes = None;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--version" => &mut version,
            "--date" => &mut date,
            "--from" => &mut from,
            "--previous" => &mut previous,
            "--out" => &mut out,
            "--notes" => &mut notes,
            _ => bail!("generate: unknown option {flag:?}"),
        };
        *slot = Some(
            args.next()
                .with_context(|| format!("generate: {flag} needs a value"))?
                .as_str(),
        );
    }
    let version: Version = version.context("generate: --version is needed")?.parse()?;
    let (Some(date), Some(out), Some(notes)) = (date, out, notes) else {
        bail!("generate: --date, --out and --notes are needed");
    };

    let changes = changes_since(from)?;
    let last: Changelog = match previous {
        Some(path) => {
            let json = fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
            serde_json::from_str(&json).with_context(|| format!("reading {path}"))?
        }
        None => Changelog::default(),
    };
    let keep = match version.channel() {
        Channel::Nightly => NIGHTLIES_KEPT,
        Channel::Release => usize::MAX,
    };
    let release_notes = changelog::release_notes(&changes);
    let count = changes.len();
    let updated = changelog::add_version(
        last,
        VersionChanges {
            version: version.to_string(),
            date: date.to_owned(),
            changes,
        },
        keep,
    );

    let json = serde_json::to_string_pretty(&updated)?;
    fs::write(out, json + "\n").with_context(|| format!("writing {out}"))?;
    fs::write(notes, release_notes + "\n").with_context(|| format!("writing {notes}"))?;
    eprintln!(
        "{version}: {count} changes since {}",
        from.unwrap_or("the first commit")
    );
    Ok(())
}

/// The changes of the commits since `from`, the newest first; all of them without it.
fn changes_since(from: Option<&str>) -> anyhow::Result<Vec<changelog::Change>> {
    let range = from.map_or_else(|| "HEAD".to_owned(), |from| format!("{from}..HEAD"));
    let format = format!("--format={LOG_FORMAT}");
    Ok(changelog::parse_log(&git(&[
        "log",
        "--no-merges",
        &format,
        &range,
    ])?))
}

fn tags() -> anyhow::Result<Vec<String>> {
    Ok(git(&["tag", "--list"])?
        .lines()
        .map(str::to_owned)
        .collect())
}

fn git(args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .context("running git")?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8(output.stdout).context("git printed text that is not UTF-8")
}
