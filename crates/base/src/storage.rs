//! Where Hermit keeps its files, and saving them without losing what was
//! there.

use std::cell::RefCell;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Context as _;
use gpui_kit::{App, AppContext as _, Subscription, Task};
use serde::de::DeserializeOwned;

use crate::private_path;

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
/// in order. Quitting waits for the last save, so a change made just before
/// Hermit quits is not lost.
pub struct Saver {
    /// `None` keeps the contents in memory only, as in tests.
    file: Option<PathBuf>,
    /// What the file holds, for the log line when a save fails.
    what: &'static str,
    /// The last save, shared with the quit handler that waits for it.
    saving: Rc<RefCell<Option<Task<()>>>>,
    _quit: Subscription,
}

impl Saver {
    pub fn new(file: Option<PathBuf>, what: &'static str, cx: &App) -> Self {
        let saving = Rc::new(RefCell::new(None::<Task<()>>));
        let quit = cx.on_app_quit({
            let saving = saving.clone();
            move |_| {
                let last = saving.borrow_mut().take();
                async move {
                    if let Some(last) = last {
                        last.await;
                    }
                }
            }
        });
        Self {
            file,
            what,
            saving,
            _quit: quit,
        }
    }

    /// Replaces the file's contents with `contents`, once earlier saves are done.
    pub fn save(&mut self, contents: Vec<u8>, cx: &App) {
        let Some(file) = self.file.clone() else {
            return;
        };
        let what = self.what;
        let mut saving = self.saving.borrow_mut();
        let previous = saving.take();
        *saving = Some(cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            if let Err(error) = write_atomically(&file, &contents) {
                tracing::error!("could not save {what}: {error:#}");
            }
        }));
    }
}

/// Moves `file` aside, to the same name with `.invalid` added, so a file
/// Hermit cannot make sense of is kept for the user instead of overwritten.
/// Returns where it went.
pub fn set_aside(file: &Path) -> anyhow::Result<PathBuf> {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".invalid");
    let aside = file.with_file_name(name);
    fs::rename(file, &aside).with_context(|| format!("moving {} aside", private_path(file)))?;
    Ok(aside)
}

/// Writes through a temporary file, so a crash mid-write cannot leave a
/// truncated file behind.
pub fn write_atomically(file: &Path, contents: &[u8]) -> anyhow::Result<()> {
    replace_file(file, |temporary| fs::write(temporary, contents))
}

/// Like [`write_atomically`], for a secret: on Linux and macOS, only the user
/// may read the file. On Windows, their profile folder sees to that.
pub fn write_secret_atomically(file: &Path, contents: &[u8]) -> anyhow::Result<()> {
    replace_file(file, |temporary| {
        // One left by a crash would keep the permissions it has.
        match fs::remove_file(temporary) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(temporary)?.write_all(contents)
    })
}

/// Has `write` make a temporary file, and puts that in place of `file`.
fn replace_file(file: &Path, write: impl FnOnce(&Path) -> io::Result<()>) -> anyhow::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", private_path(dir)))?;
    }
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let temporary = file.with_file_name(name);
    write(&temporary).with_context(|| format!("writing {}", private_path(&temporary)))?;
    fs::rename(&temporary, file).with_context(|| format!("replacing {}", private_path(file)))
}

/// A folder of its own for each test, removed when dropped.
#[cfg(any(test, feature = "test-support"))]
pub struct TestDir(PathBuf);

#[cfg(any(test, feature = "test-support"))]
impl TestDir {
    pub fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("hermit-test-{}-{name}", std::process::id())))
    }

    /// The path of `file` in the folder, which may not exist yet.
    pub fn file(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    #[cfg(unix)]
    use super::write_secret_atomically;
    use super::{Saver, TestDir, set_aside, write_atomically};

    #[gpui_kit::test]
    fn quitting_waits_for_the_last_save(cx: &mut TestAppContext) {
        let dir = TestDir::new("saver-quit");
        let file = dir.file("data.json");
        let _saver = cx.update(|cx| {
            let mut saver = Saver::new(Some(file.clone()), "test data", cx);
            saver.save(b"first".to_vec(), cx);
            saver.save(b"last".to_vec(), cx);
            saver
        });
        // Not saved yet: the saves wait for the background executor.
        assert!(!file.exists());
        cx.quit();
        assert_eq!(std::fs::read(&file).unwrap(), b"last");
    }

    #[test]
    fn a_file_set_aside_keeps_its_contents() {
        let dir = TestDir::new("set-aside");
        let file = dir.file("data.json");
        write_atomically(&file, b"kept").unwrap();
        let aside = set_aside(&file).unwrap();
        assert_eq!(aside, dir.file("data.json.invalid"));
        assert!(!file.exists());
        assert_eq!(std::fs::read(aside).unwrap(), b"kept");
    }

    #[cfg(unix)]
    #[test]
    fn a_secret_is_readable_by_the_user_only() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = TestDir::new("secret");
        let file = dir.file("secret");
        // Neither the file nor what a crash left may pass its permissions on.
        write_atomically(&file, b"readable").unwrap();
        std::fs::write(dir.file("secret.tmp"), b"readable").unwrap();

        write_secret_atomically(&file, b"secret").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"secret");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
