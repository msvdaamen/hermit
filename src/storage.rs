//! Where Hermit keeps its files, and saving them without losing what was
//! there.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use gpui_kit::{App, AppContext as _, Task};
use serde::de::DeserializeOwned;

use crate::telemetry::private_path;

/// Hermit's folder in `base`, such as the system's configuration directory,
/// named by each platform's convention.
pub fn app_dir(base: PathBuf) -> PathBuf {
    let folder = if cfg!(target_os = "linux") {
        "hermit"
    } else {
        "Hermit"
    };
    base.join(folder)
}

/// Reads a JSON file; the type's default when it does not exist.
pub fn load_json<T: DeserializeOwned + Default>(file: &Path) -> anyhow::Result<T> {
    match fs::read(file) {
        Ok(contents) => serde_json::from_slice(&contents)
            .with_context(|| format!("{} is not valid", private_path(file))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error).with_context(|| format!("reading {}", private_path(file))),
    }
}

/// Saves one file in the background, each save after the last so they land
/// in order.
pub struct Saver {
    /// `None` keeps the contents in memory only, as in tests.
    file: Option<PathBuf>,
    /// What the file holds, for the log line when a save fails.
    what: &'static str,
    saving: Option<Task<()>>,
}

impl Saver {
    pub fn new(file: Option<PathBuf>, what: &'static str) -> Self {
        Self {
            file,
            what,
            saving: None,
        }
    }

    /// Replaces the file's contents with `contents`, once earlier saves are done.
    pub fn save(&mut self, contents: Vec<u8>, cx: &App) {
        let Some(file) = self.file.clone() else {
            return;
        };
        let what = self.what;
        let previous = self.saving.take();
        self.saving = Some(cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            if let Err(error) = write_atomically(&file, &contents) {
                tracing::error!("could not save {what}: {error:#}");
            }
        }));
    }
}

/// Writes through a temporary file, so a crash mid-write cannot leave a
/// truncated file behind.
pub fn write_atomically(file: &Path, contents: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", private_path(dir)))?;
    }
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let temporary = file.with_file_name(name);
    fs::write(&temporary, contents)
        .with_context(|| format!("writing {}", private_path(&temporary)))?;
    fs::rename(&temporary, file).with_context(|| format!("replacing {}", private_path(file)))
}

/// A folder of its own for each test, removed when dropped.
#[cfg(test)]
pub struct TestDir(PathBuf);

#[cfg(test)]
impl TestDir {
    pub fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("hermit-test-{}-{name}", std::process::id())))
    }

    /// The path of `file` in the folder, which may not exist yet.
    pub fn file(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}
