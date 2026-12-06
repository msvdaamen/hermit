//! Applications from `.app` bundles in the standard application folders.
//!
//! Names come from the bundle's file name. Icons are the bundle itself: macOS
//! draws them when a result is shown (see [`icon`]).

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
    bundle: PathBuf,
}

pub(super) fn discover() -> Vec<Application> {
    let mut dirs = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }

    let mut seen = HashSet::new();
    dirs.iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "app"))
        .filter_map(|bundle| application(&bundle))
        // The same app can be linked into more than one folder.
        .filter(|application| seen.insert(application.name.clone()))
        .collect()
}

pub(super) fn open(launch: &Launch) -> anyhow::Result<()> {
    anyhow::ensure!(
        !launch.bundle.as_os_str().is_empty(),
        "the app has no bundle"
    );
    let child = Command::new("open")
        .arg(&launch.bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("opening {}", private_path(&launch.bundle)))?;
    super::reap(child, || ());
    Ok(())
}

pub(super) fn draw_icon(path: &Path, pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    path.extension()
        .is_some_and(|extension| extension == "app")
        .then(|| icon::render(path, pixels))
}

fn application(bundle: &Path) -> Option<Application> {
    let name = bundle.file_stem()?.to_str()?.to_owned();
    Some(Application {
        id: bundle.to_string_lossy().into_owned().into(),
        name: name.into(),
        description: None,
        keywords: Vec::new(),
        icon: Some(IconSet::single(bundle.into())),
        launch: super::Launch(Launch {
            bundle: bundle.to_owned(),
        }),
    })
}
