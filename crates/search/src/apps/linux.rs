//! Applications from `.desktop` entries, as the freedesktop Desktop Entry
//! specification describes them.

mod icon;
mod scope;

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Context as _;
use freedesktop_desktop_entry::{DesktopEntry, Iter as DesktopEntryPaths, get_languages_from_env};
use gpui_kit::SharedString;

use hermit_core::telemetry::private_path;

use super::Application;

/// Terminal emulators that can run a `Terminal=true` app, most preferred first,
/// with the arguments that come before the command to run.
const TERMINALS: &[(&str, &[&str])] = &[
    // Runs the terminal the user chose, where it is installed.
    ("xdg-terminal-exec", &[]),
    ("konsole", &["-e"]),
    ("ptyxis", &["--"]),
    ("kgx", &["--"]),
    ("gnome-terminal", &["--"]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("foot", &[]),
    ("wezterm", &["start", "--"]),
];

#[derive(Default, PartialEq, Eq)]
pub(super) struct Launch {
    /// The desktop file id, which names the app's systemd scope.
    app_id: String,
    /// The `Exec` command line, with its field codes removed.
    argv: Vec<String>,
    /// The `Path` key: the directory to run the app in.
    working_dir: Option<PathBuf>,
    /// The `Terminal` key: the app needs a terminal window.
    terminal: bool,
}

pub(super) fn discover() -> Vec<Application> {
    let locales = get_languages_from_env();
    let desktops = current_desktops();
    let icons = icon::IconTheme::current(&desktops);
    let mut seen = HashSet::new();

    DesktopEntryPaths::new(application_dirs().into_iter())
        .filter_map(
            |path| match DesktopEntry::from_path(path.clone(), Some(&locales)) {
                Ok(entry) => Some(entry),
                Err(error) => {
                    tracing::debug!("skipping {}: {error}", private_path(&path));
                    None
                }
            },
        )
        // Directories come in order of precedence. The first entry with an id
        // wins even when it is hidden: that is how a user removes an app.
        .filter(|entry| seen.insert(entry.appid.clone()))
        .filter(|entry| is_shown(entry, &desktops))
        .filter_map(|entry| application(&entry, &locales, &icons))
        .collect()
}

pub(super) fn draw_icon(path: &Path, pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    icon::draw(path, pixels)
}

pub(super) fn open(launch: &Launch) -> anyhow::Result<()> {
    let argv = if launch.terminal {
        in_terminal(&launch.argv, |program| find_program(program).is_some())
            .context("no terminal emulator found to run the app in")?
    } else {
        launch.argv.clone()
    };
    let (program, args) = argv.split_first().context("the app has no command")?;

    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // A startup token Hermit itself was launched with is spent; handing it
        // on would make the app's activation request fail.
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID")
        // Its own process group, so a signal meant for Hermit (Ctrl+C in the
        // terminal that started it) does not reach the app too.
        .process_group(0);
    match launch.working_dir.as_deref().filter(|dir| dir.is_dir()) {
        Some(dir) => {
            command.current_dir(dir);
        }
        None => {
            if let Some(home) = env::var_os("HOME") {
                command.current_dir(home);
            }
        }
    }

    let child = command
        .spawn()
        .with_context(|| format!("starting {}", private_path(Path::new(program))))?;
    let (pid, app_id) = (child.id(), launch.app_id.clone());
    super::reap(child, move || {
        if let Err(error) = scope::isolate(pid, &app_id) {
            // Expected where systemd does not manage the session.
            tracing::debug!("{app_id} stays in Hermit's control group: {error:#}");
        }
    });
    Ok(())
}

/// The directories that hold `.desktop` entries, in order of precedence.
fn application_dirs() -> Vec<PathBuf> {
    // The spec ignores relative paths in these variables.
    let data_home = non_empty_var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| non_empty_var("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let data_dirs =
        non_empty_var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());

    data_home
        .into_iter()
        .chain(env::split_paths(&data_dirs).filter(|dir| dir.is_absolute()))
        .map(|dir| dir.join("applications"))
        .collect()
}

/// The desktop environments `OnlyShowIn` and `NotShowIn` are matched against.
fn current_desktops() -> Vec<String> {
    env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|desktop| !desktop.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether the entry is an app that menus on this desktop should list.
fn is_shown(entry: &DesktopEntry, desktops: &[String]) -> bool {
    let is_current = |desktop: &&str| desktops.iter().any(|current| current == desktop);
    entry.type_() == Some("Application")
        && !entry.no_display()
        && !entry.hidden()
        && entry
            .only_show_in()
            .is_none_or(|only| only.iter().any(is_current))
        && !entry
            .not_show_in()
            .is_some_and(|excluded| excluded.iter().any(is_current))
        // `TryExec` names a program that must be installed for the entry to count.
        && entry
            .try_exec()
            .is_none_or(|program| find_program(program).is_some())
}

fn application(
    entry: &DesktopEntry,
    locales: &[String],
    icons: &icon::IconTheme,
) -> Option<Application> {
    let name = entry.name(locales).and_then(|name| trimmed(&name))?;
    let argv = match entry.parse_exec_with_uris(&[], locales) {
        Ok(argv) => argv,
        Err(error) => {
            tracing::debug!("skipping {}: {error}", entry.appid);
            return None;
        }
    };
    let description = entry
        .generic_name(locales)
        .and_then(|description| trimmed(&description))
        .filter(|description| *description != name);
    let keywords = entry
        .keywords(locales)
        .unwrap_or_default()
        .iter()
        .filter_map(|keyword| trimmed(keyword))
        .collect();

    Some(Application {
        id: entry.appid.clone().into(),
        name,
        description,
        keywords,
        icon: entry.icon().and_then(|icon| icons.find(icon)),
        launch: super::Launch(Launch {
            app_id: entry.appid.clone(),
            argv,
            working_dir: entry
                .path()
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
            terminal: entry.terminal(),
        }),
    })
}

/// Wraps a command line so it runs in the first installed terminal emulator.
fn in_terminal(argv: &[String], is_installed: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let (terminal, separator) = TERMINALS
        .iter()
        .find(|(terminal, _)| is_installed(terminal))?;
    Some(
        std::iter::once(*terminal)
            .chain(separator.iter().copied())
            .map(str::to_owned)
            .chain(argv.iter().cloned())
            .collect(),
    )
}

/// Resolves a program name the way a shell would: a path is used as it is,
/// a bare name is looked up in `PATH`.
fn find_program(program: &str) -> Option<PathBuf> {
    let is_executable = |path: &Path| {
        path.metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        let path = PathBuf::from(program);
        return is_executable(&path).then_some(path);
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|path| is_executable(path))
}

fn non_empty_var(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

fn trimmed(text: &str) -> Option<SharedString> {
    let text = text.trim();
    (!text.is_empty()).then(|| SharedString::from(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(contents: &str) -> DesktopEntry {
        DesktopEntry::from_str(
            "/usr/share/applications/org.example.App.desktop",
            contents,
            None::<&[&str]>,
        )
        .expect("a valid desktop entry")
    }

    fn desktops(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn shows_a_plain_application() {
        let entry = entry("[Desktop Entry]\nType=Application\nName=App\nExec=app\n");
        assert!(is_shown(&entry, &desktops(&["KDE"])));
    }

    #[test]
    fn hides_entries_menus_should_not_list() {
        for contents in [
            "[Desktop Entry]\nType=Link\nName=App\nURL=https://example.com\n",
            "[Desktop Entry]\nType=Application\nName=App\nExec=app\nNoDisplay=true\n",
            "[Desktop Entry]\nType=Application\nName=App\nExec=app\nHidden=true\n",
            "[Desktop Entry]\nType=Application\nName=App\nExec=app\nTryExec=/nonexistent/app\n",
        ] {
            assert!(
                !is_shown(&entry(contents), &desktops(&["KDE"])),
                "{contents}"
            );
        }
    }

    #[test]
    fn honors_only_show_in_and_not_show_in() {
        let only_gnome =
            entry("[Desktop Entry]\nType=Application\nName=App\nExec=app\nOnlyShowIn=GNOME;\n");
        assert!(!is_shown(&only_gnome, &desktops(&["KDE"])));
        assert!(is_shown(&only_gnome, &desktops(&["ubuntu", "GNOME"])));

        let not_kde =
            entry("[Desktop Entry]\nType=Application\nName=App\nExec=app\nNotShowIn=KDE;\n");
        assert!(!is_shown(&not_kde, &desktops(&["KDE"])));
        assert!(is_shown(&not_kde, &desktops(&["GNOME"])));
    }

    #[test]
    fn reads_the_name_description_and_command() {
        let entry = entry(
            "[Desktop Entry]\nType=Application\nName=Firefox\nGenericName=Web Browser\n\
             Keywords=Internet;WWW;\nExec=firefox %u\nPath=/tmp\n",
        );
        let icons = icon::IconTheme::hicolor();
        let application = application(&entry, &[], &icons).expect("an application");

        assert_eq!(application.id().as_ref(), "org.example.App");
        assert_eq!(application.name().as_ref(), "Firefox");
        assert_eq!(
            application.description().map(AsRef::as_ref),
            Some("Web Browser")
        );
        assert_eq!(application.keywords(), ["Internet", "WWW"]);
        let launch = application.into_launch().0;
        assert_eq!(launch.argv, ["firefox"]);
        assert_eq!(launch.working_dir.as_deref(), Some(Path::new("/tmp")));
    }

    #[test]
    fn skips_entries_without_a_name_or_command() {
        let icons = icon::IconTheme::hicolor();
        let nameless = entry("[Desktop Entry]\nType=Application\nName= \nExec=app\n");
        assert!(application(&nameless, &[], &icons).is_none());
        let commandless = entry("[Desktop Entry]\nType=Application\nName=App\n");
        assert!(application(&commandless, &[], &icons).is_none());
    }

    #[test]
    fn runs_terminal_apps_in_the_first_installed_terminal() {
        let argv = vec!["htop".to_owned()];
        assert_eq!(
            in_terminal(&argv, |terminal| terminal == "konsole"),
            Some(vec!["konsole".into(), "-e".into(), "htop".into()])
        );
        assert_eq!(
            in_terminal(&argv, |terminal| terminal == "wezterm"),
            Some(vec![
                "wezterm".into(),
                "start".into(),
                "--".into(),
                "htop".into()
            ])
        );
        assert_eq!(in_terminal(&argv, |_| false), None);
    }
}
