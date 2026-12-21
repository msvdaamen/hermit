//! Finds the command line tools of the providers.

use std::env;
use std::path::{Path, PathBuf};

use crate::{Provider, Settings};

/// What the file of a program may end in.
#[cfg(not(target_os = "windows"))]
const EXTENSIONS: &[&str] = &[""];
/// npm installs a `.cmd` that starts the program.
#[cfg(target_os = "windows")]
const EXTENSIONS: &[&str] = &[".exe", ".cmd"];

/// The tool of `provider`: where the user says it is, or else where it is
/// found. `None` when it is not there: a tool found elsewhere is not the one
/// the user means.
pub(crate) fn locate(provider: Provider, settings: &Settings) -> Option<PathBuf> {
    match settings.program(provider) {
        Some(program) => {
            let program = expand_home(program, env::home_dir().as_deref());
            (program.is_absolute() && is_program(&program)).then_some(program)
        }
        None => find(provider, &folders()),
    }
}

/// `path` with a `~` in front replaced by the folder `home`, as a shell does:
/// people copy paths like that.
fn expand_home(path: &Path, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix("~"), home) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path.to_owned(),
    }
}

/// The tool of `provider`, in the first of `folders` that has it.
fn find(provider: Provider, folders: &[PathBuf]) -> Option<PathBuf> {
    folders
        .iter()
        // A relative one would depend on where Hermit was started.
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| {
            EXTENSIONS
                .iter()
                .map(move |extension| folder.join(format!("{}{extension}", provider.program())))
        })
        .find(|file| is_program(file))
}

/// Where to look: the folders of `PATH`, then where the tools' installers put
/// them. A terminal has those in its `PATH`, set by the user's shell, but an
/// app started by the desktop usually does not.
fn folders() -> Vec<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = env::split_paths(&path).collect();
    if let Some(home) = env::home_dir() {
        folders.extend(
            [
                // Claude Code's and Codex's own installers.
                ".local/bin",
                // Other ways to install them: npm (as many set it up to work
                // without administrator rights), Bun, Volta and pnpm.
                ".npm-global/bin",
                ".bun/bin",
                ".volta/bin",
                ".local/share/pnpm",
            ]
            .map(|folder| home.join(folder)),
        );
    }
    #[cfg(target_os = "windows")]
    if let Some(data) = env::var_os("APPDATA") {
        folders.push(PathBuf::from(data).join("npm"));
    }
    #[cfg(not(target_os = "windows"))]
    folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    folders
}

#[cfg(unix)]
fn is_program(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    file.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(file: &Path) -> bool {
    file.is_file()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use hermit_base::storage::TestDir;

    use super::{EXTENSIONS, expand_home, find, locate};
    use crate::{Provider, Settings};

    fn install(folder: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(folder).unwrap();
        let file = folder.join(format!("{name}{}", EXTENSIONS[0]));
        fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        file
    }

    #[test]
    fn a_tool_is_found_in_the_first_folder_that_has_it() {
        let dir = TestDir::new("ai-find");
        let folders = ["missing", "first", "second"].map(|name| dir.file(name));
        install(&folders[1], "other");
        assert_eq!(find(Provider::Claude, &folders), None);

        let second = install(&folders[2], "claude");
        assert_eq!(find(Provider::Claude, &folders), Some(second));
        let first = install(&folders[1], "claude");
        assert_eq!(find(Provider::Claude, &folders), Some(first));
        assert_eq!(find(Provider::OpenAi, &folders), None);
    }

    #[test]
    fn the_program_the_user_names_is_the_only_one_used() {
        let dir = TestDir::new("ai-locate");
        let program = install(&dir.file("bin"), "claude");
        let mut settings = Settings::default();
        settings.set_program(Provider::Claude, Some(program.clone()));
        assert_eq!(locate(Provider::Claude, &settings), Some(program));

        for missing in [dir.file("bin").join("nope"), "claude".into()] {
            settings.set_program(Provider::Claude, Some(missing));
            assert_eq!(locate(Provider::Claude, &settings), None);
        }
    }

    #[test]
    fn a_tilde_is_the_home_folder() {
        let home = Path::new("/home/ada");
        let expand = |path| expand_home(Path::new(path), Some(home));
        assert_eq!(expand("~/bin/claude"), home.join("bin/claude"));
        assert_eq!(expand("/bin/~/claude"), Path::new("/bin/~/claude"));
        assert_eq!(expand("~ada/claude"), Path::new("~ada/claude"));
        assert_eq!(expand_home(Path::new("~/a"), None), Path::new("~/a"));
    }

    #[test]
    fn a_folder_is_not_a_tool() {
        let dir = TestDir::new("ai-find-folder");
        let folder = dir.file("bin");
        fs::create_dir_all(folder.join(format!("claude{}", EXTENSIONS[0]))).unwrap();
        assert_eq!(find(Provider::Claude, &[folder]), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_run_is_not_a_tool() {
        let dir = TestDir::new("ai-find-file");
        let folder = dir.file("bin");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("claude"), "").unwrap();
        assert_eq!(find(Provider::Claude, &[folder]), None);
    }
}
