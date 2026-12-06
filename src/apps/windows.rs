//! Applications from the Start menu's shortcuts (`.lnk` files).
//!
//! Names come from the shortcut's file name. Icons are the shortcut itself:
//! Windows draws them when a result is shown (see [`icon`]).

mod icon;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Context as _;

use super::Application;
use crate::icon_set::IconSet;
use crate::telemetry::private_path;

#[derive(Default, PartialEq, Eq)]
pub(super) struct Launch {
    shortcut: PathBuf,
}

pub(super) fn discover() -> Vec<Application> {
    let start_menus = ["ProgramData", "APPDATA"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|dir| PathBuf::from(dir).join(r"Microsoft\Windows\Start Menu\Programs"));

    let mut shortcuts = Vec::new();
    for dir in start_menus {
        collect_shortcuts(&dir, &mut shortcuts);
    }

    let mut seen = HashSet::new();
    shortcuts
        .iter()
        .filter_map(|shortcut| application(shortcut))
        // The machine-wide and per-user menus often both hold an app.
        .filter(|application| seen.insert(application.name.to_lowercase()))
        .collect()
}

pub(super) fn draw_icon(path: &Path, pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        .then(|| icon::render(path, pixels))
}

pub(super) fn open(launch: &Launch) -> anyhow::Result<()> {
    anyhow::ensure!(
        !launch.shortcut.as_os_str().is_empty(),
        "the app has no shortcut"
    );
    // Explorer resolves the shortcut, its arguments and working directory.
    Command::new("explorer")
        .arg(&launch.shortcut)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("opening {}", private_path(&launch.shortcut)))?;
    Ok(())
}

fn collect_shortcuts(dir: &Path, shortcuts: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            collect_shortcuts(&path, shortcuts);
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        {
            shortcuts.push(path);
        }
    }
}

fn application(shortcut: &Path) -> Option<Application> {
    let name = shortcut.file_stem()?.to_str()?.to_owned();
    // Start menu folders also hold uninstallers and help links.
    if name.to_lowercase().contains("uninstall") {
        return None;
    }
    Some(Application {
        id: shortcut.to_string_lossy().into_owned().into(),
        name: name.into(),
        description: None,
        keywords: Vec::new(),
        icon: Some(IconSet::single(shortcut.into())),
        launch: super::Launch(Launch {
            shortcut: shortcut.to_owned(),
        }),
    })
}
