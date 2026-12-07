//! Hermit's parts working together: the launcher listing the catalog, the
//! calculator and Hermit's commands, as `main` puts them together.

use std::sync::Arc;
use std::time::SystemTime;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Role, TestAppContext, Window};

use hermit_apps::Launch;
use hermit_calculator::Rates;
use hermit_search::{Catalog, ItemAction, ItemId, ItemKind, SearchItem, usage};

use crate::commands;

fn app(title: &str) -> Arc<SearchItem> {
    Arc::new(SearchItem::new(
        ItemId::new(ItemKind::Application, title),
        ItemKind::Application,
        title.into(),
        None,
        &[],
        ItemAction::OpenApplication(Launch::placeholder()),
    ))
}

fn catalog(titles: &[&str]) -> Catalog {
    Catalog::with_items(titles.iter().map(|title| app(title)).collect())
}

/// The apps titled `titles`, and Hermit's own commands.
fn catalog_with_commands(titles: &[&str]) -> Catalog {
    let commands = commands::ALL
        .iter()
        .map(|&command| Arc::new(SearchItem::from_command(command)));
    Catalog::with_items(
        titles
            .iter()
            .map(|title| app(title))
            .chain(commands)
            .collect(),
    )
}

fn rows(window: &Window) -> Vec<String> {
    window
        .find_all_by_role(Role::ListBoxOption)
        .into_iter()
        .filter_map(|row| row.label().map(str::to_owned))
        .collect()
}

fn selected(window: &Window) -> Option<String> {
    window
        .find_all_by_role(Role::ListBoxOption)
        .into_iter()
        .find(|row| row.selected() == Some(true))
        .and_then(|row| row.label().map(str::to_owned))
}

fn open_launcher(cx: &mut TestAppContext, titles: &[&str]) -> AnyWindowHandle {
    open_launcher_with(cx, catalog(titles))
}

/// Sets Hermit up as `main` does, but with `catalog` in place of a scan,
/// and with nothing kept on disk or asked of the system. Then opens the
/// launcher.
fn open_launcher_with(cx: &mut TestAppContext, catalog: Catalog) -> AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        hermit_ui::theme::init(cx);
        hermit_preferences::init(Default::default(), None, cx);
        cx.set_global(catalog);
        usage::init(None, cx);
        hermit_calculator::init_with(None, Some(fetch_rates), cx);
        hermit_launcher::init(crate::SEARCH_PLACEHOLDER, crate::result_providers(), cx);
        hermit_autostart::init_for_test(false, false, cx);
        hermit_hotkey::init_for_test(Vec::new(), cx);
        hermit_settings::init(cx);
        hermit_launcher::open_for_test(cx)
    })
}

/// Stands in for the bank: one euro buys 1.05 dollars.
fn fetch_rates() -> anyhow::Result<Rates> {
    Ok(Rates::new("2026-11-27", &[("USD", 1.05)]))
}

/// Performs `action`, then lets the app settle and renders the result.
/// The search field reports changes once the current update ends, so
/// typing only shows in the list after this. Fails once the window closed.
fn act(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    action: impl FnOnce(&mut Window, &mut App),
) -> anyhow::Result<()> {
    cx.update_window(handle, |_, window, cx| action(window, cx))?;
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
}

#[gpui_kit::test]
fn typing_finds_apps_and_commands(cx: &mut TestAppContext) {
    let handle = open_launcher_with(cx, catalog_with_commands(&["Files", "Firefox"]));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(rows(window), ["Files", "Firefox", "Hermit Settings"]);
        assert_eq!(selected(window).as_deref(), Some("Files"));
        // Each section's header says what kind its rows are.
        assert!(window.find_all("kind").is_empty());
    })
    .unwrap();

    act(cx, handle, |window, cx| window.input("fire", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert_eq!(rows(window), ["Firefox"]);
        assert_eq!(selected(window).as_deref(), Some("Firefox"));
    })
    .unwrap();

    // Matches of every kind share one list, so each row names its own.
    act(cx, handle, |window, cx| window.press("escape", cx)).unwrap();
    act(cx, handle, |window, cx| window.input("i", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        let listed = rows(window);
        assert!(listed.contains(&"Files".to_owned()), "{listed:?}");
        assert!(listed.contains(&"Hermit Settings".to_owned()), "{listed:?}");
        assert_eq!(window.find_all("kind").len(), listed.len());
    })
    .unwrap();
    act(cx, handle, |window, cx| window.press("escape", cx)).unwrap();
    act(cx, handle, |window, cx| window.input("fire", cx)).unwrap();

    act(cx, handle, |window, cx| window.input("zzz", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert!(rows(window).is_empty());
        assert_eq!(
            window.find("empty-state").label(),
            Some("No results for “firezzz”")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_list_says_so_while_apps_are_still_being_scanned(cx: &mut TestAppContext) {
    let handle = open_launcher_with(cx, Catalog::default());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("empty-state").label(),
            Some("Loading applications…")
        );
    })
    .unwrap();

    // The scan finishes, having found nothing.
    cx.update(|cx| cx.set_global(catalog(&[])));
    act(cx, handle, |_, _| ()).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert_eq!(
            window.find("empty-state").label(),
            Some("No applications found")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_rescan_keeps_the_selected_row_in_view(cx: &mut TestAppContext) {
    let apps: Vec<String> = (1..=20).map(|n| format!("App {n:02}")).collect();
    let titles: Vec<&str> = apps.iter().map(String::as_str).collect();
    let handle = open_launcher(cx, &titles);
    for _ in 0..6 {
        act(cx, handle, |window, cx| window.press("down", cx)).unwrap();
    }
    cx.update_window(handle, |_, window, _| {
        assert_eq!(selected(window).as_deref(), Some("App 07"));
    })
    .unwrap();

    // Ten apps installed since: they sort above the selection and push it
    // past the bottom of the list.
    let installed: Vec<String> = (1..=10).map(|n| format!("Added {n:02}")).collect();
    let rescanned: Vec<&str> = installed.iter().chain(&apps).map(String::as_str).collect();
    let rescanned = catalog(&rescanned);
    cx.update(|cx| cx.set_global(rescanned));
    act(cx, handle, |_, _| ()).unwrap();

    // Only rows in view are rendered, so finding it proves it is visible.
    cx.update_window(handle, |_, window, _| {
        assert_eq!(selected(window).as_deref(), Some("App 07"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn enter_reports_an_app_that_would_not_open(cx: &mut TestAppContext) {
    let handle = open_launcher(cx, &["Files", "Firefox"]);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("down", cx);
        window.press("enter", cx);
        // The placeholder app cannot be opened: the launcher stays open and
        // says so, with the reason, which differs by platform.
        let error = window.find("error").label().map(str::to_owned);
        assert!(
            error
                .as_deref()
                .is_some_and(|error| error.starts_with("Could not open “Firefox”: the app has no ")),
            "{error:?}"
        );
        assert_eq!(selected(window).as_deref(), Some("Firefox"));
    })
    .unwrap();
    // Nor does it count as opened.
    cx.update(|cx| {
        let firefox = ItemId::new(ItemKind::Application, "Firefox");
        assert_eq!(usage::get(cx).score(&firefox, SystemTime::now()), 0.);
    });
}

#[gpui_kit::test]
fn the_settings_command_opens_the_settings_window(cx: &mut TestAppContext) {
    let handle = open_launcher_with(cx, catalog_with_commands(&["Settings"]));
    act(cx, handle, |window, cx| window.input("settings", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert_eq!(rows(window), ["Settings", "Hermit Settings"]);
    })
    .unwrap();

    act(cx, handle, |window, cx| window.press("down", cx)).unwrap();
    // The launcher closes, and the settings window takes its place.
    assert!(act(cx, handle, |window, cx| window.press("enter", cx)).is_err());
    let windows = cx.update(|cx| cx.windows());
    assert_eq!(windows.len(), 1);
    assert_ne!(windows[0], handle);
}

#[gpui_kit::test]
fn an_item_opened_before_ranks_above_an_equal_match(cx: &mut TestAppContext) {
    let handle = open_launcher_with(cx, catalog_with_commands(&["Settings"]));
    act(cx, handle, |window, cx| window.input("settings", cx)).unwrap();
    act(cx, handle, |window, cx| window.press("down", cx)).unwrap();
    assert!(act(cx, handle, |window, cx| window.press("enter", cx)).is_err());

    // Another launcher, with what the last one changed.
    let handle = cx.update(hermit_launcher::open_for_test);
    act(cx, handle, |window, cx| window.input("settings", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert_eq!(rows(window), ["Hermit Settings", "Settings"]);
        assert_eq!(selected(window).as_deref(), Some("Hermit Settings"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn enter_copies_the_calculators_answer(cx: &mut TestAppContext) {
    let handle = open_launcher(cx, &["Files", "Firefox"]);
    act(cx, handle, |window, cx| window.input("12*7%", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert_eq!(rows(window), ["0.84"]);
        assert_eq!(selected(window).as_deref(), Some("0.84"));
    })
    .unwrap();

    // The launcher closes, with the answer ready to paste.
    assert!(act(cx, handle, |window, cx| window.press("enter", cx)).is_err());
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("0.84"));
}

#[gpui_kit::test]
fn the_answer_sits_above_matching_items(cx: &mut TestAppContext) {
    let handle = open_launcher(cx, &["Files", "Tomorrow Planner"]);
    act(cx, handle, |window, cx| window.input("tomorrow", cx)).unwrap();
    cx.update_window(handle, |_, window, cx| {
        let rows = rows(window);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], "Tomorrow Planner");
        assert_eq!(selected(window), Some(rows[0].clone()));
        window.press("down", cx);
        assert_eq!(selected(window).as_deref(), Some("Tomorrow Planner"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_word_or_a_number_alone_is_no_calculation(cx: &mut TestAppContext) {
    let handle = open_launcher(cx, &["Files", "Firefox"]);
    act(cx, handle, |window, cx| window.input("f", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert_eq!(rows(window), ["Files", "Firefox"]);
    })
    .unwrap();
    act(cx, handle, |window, cx| window.input("42", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert!(rows(window).is_empty());
        assert_eq!(
            window.find("empty-state").label(),
            Some("No results for “f42”")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn converting_money_fetches_exchange_rates_then_answers(cx: &mut TestAppContext) {
    let handle = open_launcher(cx, &["Files"]);
    // The first query that needs rates fetches them; the answer follows
    // once they arrive.
    act(cx, handle, |window, cx| window.input("100 usd in eur", cx)).unwrap();
    cx.update_window(handle, |_, window, _| {
        assert_eq!(rows(window), ["95.24 EUR"]);
    })
    .unwrap();
}
