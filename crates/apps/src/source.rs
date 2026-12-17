//! Applications as the launcher lists them: each one [`discover`] finds, as
//! an item `hermit_search` ranks, shows and opens.

use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::{AnyView, App, Window};
use hermit_search::{ItemAction, ItemId, ItemKind, SearchItem, Source};
use hermit_telemetry::metrics;

use crate::{Application, Launch, discover};

/// The kind of an application's item.
pub const APPLICATION: ItemKind = ItemKind::new(
    "application",
    "Application",
    "Applications",
    IconName::AppWindow,
);

/// The installed applications, for the app to hand to `hermit_search::init`.
/// They are read again each time the launcher opens, so apps installed or
/// removed since show up.
pub fn source() -> Source {
    Source::scanned(APPLICATION, scan)
}

/// Reads the installed applications, sorted by name. Blocks on the file
/// system: the catalog calls it on a background thread.
fn scan() -> Vec<SearchItem> {
    let span = tracing::info_span!("apps.discover", apps.count = tracing::field::Empty).entered();
    let started = Instant::now();
    let items: Vec<_> = discover().into_iter().map(item).collect();
    span.record("apps.count", items.len());
    metrics::duration("hermit.apps.discover.duration", started.elapsed(), &[]);
    tracing::debug!("found {} applications", items.len());
    items
}

fn item(application: Application) -> SearchItem {
    let id = ItemId::new(APPLICATION, application.id());
    let title = application.name().clone();
    let subtitle = application.description().cloned();
    let keywords = application.keywords().to_vec();
    let icon = application.icon().cloned();
    SearchItem::new(
        id,
        APPLICATION,
        title,
        subtitle,
        &keywords,
        OpenApplication(application.into_launch()),
    )
    .with_icon(icon)
}

/// Opening an application's item starts the application.
#[derive(PartialEq, Eq)]
struct OpenApplication(Launch);

impl ItemAction for OpenApplication {
    fn perform(&self, _: &mut Window, _: &mut App) -> anyhow::Result<Option<AnyView>> {
        self.0.open().map(|()| None)
    }
}

/// An application that cannot be opened, for tests that list some. Its id
/// is its `title`.
#[cfg(any(test, feature = "test-support"))]
pub fn placeholder(title: &str) -> SearchItem {
    SearchItem::new(
        ItemId::new(APPLICATION, title),
        APPLICATION,
        title.to_owned().into(),
        None,
        &[],
        OpenApplication(Launch::placeholder()),
    )
}

#[cfg(test)]
mod tests {
    use hermit_search::ItemId;

    use super::{APPLICATION, placeholder};

    #[test]
    fn an_application_keeps_the_id_its_usage_is_remembered_by() {
        // `usage.json` is keyed by these strings: another kind id would
        // forget every app the user opened.
        let id = serde_json::to_string(&ItemId::new(APPLICATION, "firefox.desktop")).unwrap();
        assert_eq!(id, r#""application:firefox.desktop""#);
        assert_eq!(
            placeholder("Firefox").id(),
            &ItemId::new(APPLICATION, "Firefox")
        );
    }

    #[test]
    fn telemetry_names_applications_as_before() {
        assert_eq!(APPLICATION.as_str(), "application");
    }
}
