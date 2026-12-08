//! Paths as Hermit logs them: without the user's name.

use std::fmt;
use std::path::{Path, PathBuf};

/// Formats `path` with the user's home directory replaced by `~`, so log lines
/// (which are sent as telemetry) do not carry the user name.
pub fn private_path(path: &Path) -> PrivatePath<'_> {
    PrivatePath::with_home(path, std::env::home_dir())
}

/// A path that displays without the user's home directory; see [`private_path`].
pub struct PrivatePath<'a> {
    path: &'a Path,
    home: Option<PathBuf>,
}

impl<'a> PrivatePath<'a> {
    /// `path`, displayed with `home` replaced by `~`. For a home directory that
    /// is not necessarily this process's, as in a crash report being scrubbed.
    pub fn with_home(path: &'a Path, home: Option<PathBuf>) -> Self {
        Self { path, home }
    }
}

impl fmt::Display for PrivatePath<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let relative = self
            .home
            .as_deref()
            .filter(|home| !home.as_os_str().is_empty())
            .and_then(|home| self.path.strip_prefix(home).ok());
        match relative {
            Some(relative) if relative.as_os_str().is_empty() => f.write_str("~"),
            Some(relative) => {
                write!(f, "~{}{}", std::path::MAIN_SEPARATOR, relative.display())
            }
            None => self.path.display().fmt(f),
        }
    }
}

/// Unix paths only: on Windows, the part after `~` is joined with `\`.
#[cfg(all(test, unix))]
mod tests {
    use std::path::{Path, PathBuf};

    use super::PrivatePath;

    fn private(path: &str, home: &str) -> String {
        PrivatePath::with_home(Path::new(path), Some(PathBuf::from(home))).to_string()
    }

    #[test]
    fn private_path_hides_home_directory() {
        assert_eq!(
            private("/home/alice/.local/share/applications", "/home/alice"),
            "~/.local/share/applications"
        );
        assert_eq!(private("/home/alice", "/home/alice"), "~");
    }

    #[test]
    fn private_path_keeps_paths_outside_home() {
        assert_eq!(
            private("/run/user/1000/hermit.lock", "/home/alice"),
            "/run/user/1000/hermit.lock"
        );
        assert_eq!(private("/home/alice2/x", "/home/alice"), "/home/alice2/x");
    }
}
