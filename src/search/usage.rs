//! What the user opens from the launcher, remembered so the items they open
//! often and recently rank above the rest.
//!
//! Each open is worth 1 when it happens and half as much every
//! [`HALF_LIFE`] after. An item's score is the sum of its opens, so it keeps
//! one number and the time it was last brought up to date. The history stays
//! on this computer, in a JSON file in the user's data directory, and is never
//! sent anywhere.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::{App, BorrowAppContext as _, Global};
use serde::{Deserialize, Serialize};

use super::ItemId;
use crate::storage::{self, Saver};

const FILE_NAME: &str = "usage.json";

/// How long it takes an open to count half as much. Two weeks lets a habit
/// build up over a few days and fade over a few weeks.
const HALF_LIFE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// Scores below this are forgotten when the history is saved: an item opened
/// once, about three months ago.
const FORGOTTEN: f64 = 0.01;

/// How often and how recently each item was opened.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    items: HashMap<ItemId, Opens>,
}

/// The opens of one item.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Opens {
    /// Every open, each worth 1 when it happened and halved every
    /// [`HALF_LIFE`] since, as of `at`.
    score: f64,
    /// When `score` was last brought up to date, in seconds since the Unix epoch.
    at: u64,
}

impl Opens {
    fn score_at(self, now: u64) -> f64 {
        let elapsed = now.saturating_sub(self.at) as f64;
        self.score * 0.5_f64.powf(elapsed / HALF_LIFE.as_secs_f64())
    }
}

impl Usage {
    /// How often and how recently the item with `id` was opened, as of `now`:
    /// 0 for one never opened, 1 for one opened once just now, and about 20
    /// for one opened every day for months.
    pub fn score(&self, id: &ItemId, now: SystemTime) -> f64 {
        self.items
            .get(id)
            .map_or(0., |opens| opens.score_at(unix_secs(now)))
    }

    /// Counts an open of the item with `id` at `now`.
    pub fn record(&mut self, id: &ItemId, now: SystemTime) {
        let now = unix_secs(now);
        let opens = self
            .items
            .entry(id.clone())
            .or_insert(Opens { score: 0., at: now });
        // A clock set back counts the time since as none.
        let now = now.max(opens.at);
        *opens = Opens {
            score: opens.score_at(now) + 1.,
            at: now,
        };
    }

    /// Drops the items whose opens no longer count for anything, such as
    /// apps that were uninstalled long ago.
    fn forget_old(&mut self, now: SystemTime) {
        let now = unix_secs(now);
        self.items
            .retain(|_, opens| opens.score_at(now) >= FORGOTTEN);
    }
}

fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The usage as a GPUI global, with the file it is saved to.
struct Store {
    usage: Usage,
    saver: Saver,
}

impl Global for Store {}

/// The file the usage is kept in, or `None` when the system names no data
/// directory.
pub fn file() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| storage::app_dir(dir).join(FILE_NAME))
}

/// Reads the usage from `file`, then makes it the global one, saved to `file`
/// after every open; `None` keeps it in memory only, as in tests. A file that
/// cannot be read starts the history afresh.
pub fn init(file: Option<PathBuf>, cx: &mut App) {
    let usage = match file.as_deref().map(load) {
        Some(Ok(usage)) => usage,
        Some(Err(error)) => {
            tracing::warn!("starting a new usage history: {error:#}");
            Usage::default()
        }
        None => Usage::default(),
    };
    cx.set_global(Store {
        usage,
        saver: Saver::new(file, "the usage history"),
    });
}

pub fn get(cx: &App) -> &Usage {
    &cx.global::<Store>().usage
}

/// Counts an open of the item with `id`, now, and saves the history in the
/// background.
pub fn record(id: &ItemId, cx: &mut App) {
    cx.update_global::<Store, _>(|store, cx| {
        let now = SystemTime::now();
        store.usage.record(id, now);
        store.usage.forget_old(now);
        store.saver.save(contents(&store.usage), cx);
    });
}

/// Reads the usage from `file`; none when it does not exist.
fn load(file: &Path) -> anyhow::Result<Usage> {
    storage::load_json(file)
}

/// The file's contents for `usage`. Not pretty-printed: nobody edits it, and
/// it grows with every item opened.
fn contents(usage: &Usage) -> Vec<u8> {
    serde_json::to_vec(usage).expect("usage serializes to JSON")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::{HALF_LIFE, Usage, contents, load};
    use crate::search::{ItemId, ItemKind};
    use crate::storage::{TestDir, write_atomically};

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn id(key: &str) -> ItemId {
        ItemId::new(ItemKind::Application, key)
    }

    fn start() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn an_item_never_opened_scores_nothing() {
        assert_eq!(Usage::default().score(&id("firefox"), start()), 0.);
    }

    #[test]
    fn each_open_counts_and_fades_by_half_every_half_life() {
        let mut usage = Usage::default();
        usage.record(&id("firefox"), start());
        assert!(close(usage.score(&id("firefox"), start()), 1.));
        assert!(close(usage.score(&id("firefox"), start() + HALF_LIFE), 0.5));

        usage.record(&id("firefox"), start() + HALF_LIFE);
        assert!(close(usage.score(&id("firefox"), start() + HALF_LIFE), 1.5));
        assert!(close(
            usage.score(&id("firefox"), start() + HALF_LIFE * 2),
            0.75
        ));
    }

    #[test]
    fn recent_opens_outweigh_old_ones() {
        let mut usage = Usage::default();
        // Files every day for a week, a month ago; Firefox twice, yesterday.
        for day in 0..7 {
            usage.record(&id("files"), start() + DAY * day);
        }
        let now = start() + DAY * 37;
        usage.record(&id("firefox"), now - DAY);
        usage.record(&id("firefox"), now - DAY);
        assert!(usage.score(&id("firefox"), now) > usage.score(&id("files"), now));
    }

    #[test]
    fn a_clock_set_back_does_not_inflate_the_score() {
        let mut usage = Usage::default();
        usage.record(&id("firefox"), start());
        usage.record(&id("firefox"), start() - DAY * 30);
        assert!(close(usage.score(&id("firefox"), start()), 2.));
    }

    #[test]
    fn opens_that_no_longer_count_are_forgotten() {
        let mut usage = Usage::default();
        usage.record(&id("old"), start());
        usage.record(&id("recent"), start() + DAY * 90);
        // About three months on, the old open still just counts.
        usage.forget_old(start() + DAY * 90);
        assert_eq!(usage.items.len(), 2);
        usage.forget_old(start() + DAY * 100);
        assert_eq!(usage.score(&id("old"), start()), 0.);
        assert!(usage.score(&id("recent"), start() + DAY * 100) > 0.);
    }

    #[test]
    fn saved_usage_loads_back() {
        let dir = TestDir::new("usage-round-trip");
        let file = dir.file("usage.json");
        assert_eq!(load(&file).unwrap(), Usage::default());

        let mut usage = Usage::default();
        usage.record(&id("firefox"), start());
        write_atomically(&file, &contents(&usage)).unwrap();
        assert_eq!(load(&file).unwrap(), usage);
    }

    #[test]
    fn an_invalid_file_is_an_error() {
        let dir = TestDir::new("usage-invalid");
        let file = dir.file("usage.json");
        write_atomically(&file, b"[1, 2").unwrap();
        assert!(load(&file).is_err());
    }
}
