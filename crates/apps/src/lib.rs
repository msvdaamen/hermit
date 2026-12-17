//! Installed applications: finding them, opening them, and listing them in
//! the launcher.
//!
//! Each platform has its own idea of an installed application: a `.desktop`
//! entry on Linux, an `.app` bundle on macOS, a Start menu shortcut on Windows.
//! [`discover`] reads them into [`Application`]s, each with the [`IconSet`]
//! that `hermit_icons` draws its icon from, and [`Launch::open`] opens one.
//!
//! The app sees none of that: [`source()`] is all of them as items of the
//! launcher, of the kind [`APPLICATION`], which the app hands to
//! `hermit_search`.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod source;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use windows as platform;

use gpui_kit::SharedString;
use hermit_icons::IconSet;

#[cfg(any(test, feature = "test-support"))]
pub use crate::source::placeholder;
pub use crate::source::{APPLICATION, source};

/// An installed application, as the platform describes it.
struct Application {
    id: SharedString,
    name: SharedString,
    description: Option<SharedString>,
    keywords: Vec<SharedString>,
    icon: Option<IconSet>,
    launch: Launch,
}

impl Application {
    /// Identifies the application across rescans: the desktop file id on
    /// Linux, the bundle or shortcut path elsewhere.
    fn id(&self) -> &SharedString {
        &self.id
    }

    fn name(&self) -> &SharedString {
        &self.name
    }

    /// A short description, such as "Web Browser".
    fn description(&self) -> Option<&SharedString> {
        self.description.as_ref()
    }

    /// Other words the application should be found by.
    fn keywords(&self) -> &[SharedString] {
        &self.keywords
    }

    /// The application's icon, as image files (PNG or SVG) per size, or the
    /// app bundle (macOS) or shortcut (Windows) whose icon the system draws.
    fn icon(&self) -> Option<&IconSet> {
        self.icon.as_ref()
    }

    fn into_launch(self) -> Launch {
        self.launch
    }
}

/// How to open an application.
#[derive(PartialEq, Eq)]
struct Launch(platform::Launch);

impl Launch {
    /// Starts the application, detached from Hermit.
    fn open(&self) -> anyhow::Result<()> {
        platform::open(&self.0)
    }

    /// Stands in for a real app in tests. Opening it fails on every platform.
    #[cfg(any(test, feature = "test-support"))]
    fn placeholder() -> Self {
        Self(platform::Launch::default())
    }
}

/// Reads the installed applications, sorted by name. Blocks on the file
/// system, so call it off the main thread.
fn discover() -> Vec<Application> {
    let mut applications = platform::discover();
    applications.sort_by_cached_key(|application| application.name.to_lowercase());
    applications
}

/// Waits for a launched process on a thread of its own, so it does not stay a
/// zombie after it exits. Hermit outlives most of the apps it opens.
///
/// `before_waiting` runs on that thread first, while the process is certain to
/// still have its process id: the place for slow work on a new process.
#[cfg(unix)]
fn reap(mut child: std::process::Child, before_waiting: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("hermit-reaper".to_owned())
        .spawn(move || {
            before_waiting();
            child.wait()
        });
    if let Err(error) = spawned {
        tracing::warn!("could not wait for a launched app: {error}");
    }
}
