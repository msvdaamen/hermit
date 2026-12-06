//! Applications from `.desktop` entries, as the freedesktop Desktop Entry
//! specification describes them.

mod scope;

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::Context as _;
use freedesktop_desktop_entry::{DesktopEntry, Iter as DesktopEntryPaths, get_languages_from_env};
use gpui_kit::SharedString;

use super::Application;
use crate::icon_set::IconSet;
use crate::telemetry::private_path;

/// The size, in logical pixels, a result row draws an icon at:
/// `components::result_row::ICON_SIZE` at the default text size.
const ICON_SIZE: u16 = 24;

/// The display scales icons are looked up for: themes draw an icon separately
/// for HiDPI (`24x24@2x`), and the row picks the one for its display.
const DISPLAY_SCALES: [u16; 2] = [1, 2];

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
    let icons = IconTheme::current(&desktops);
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

/// Every icon here is an image file: none needs drawing by the system.
pub(super) fn draw_icon(_path: &Path, _pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    None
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

fn application(entry: &DesktopEntry, locales: &[String], icons: &IconTheme) -> Option<Application> {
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

/// The icon theme the desktop uses, with `hicolor` (every app's fallback)
/// behind it.
struct IconTheme {
    name: String,
}

impl IconTheme {
    fn current(desktops: &[String]) -> Self {
        let name = if desktops.iter().any(|desktop| desktop == "KDE") {
            // Plasma's default when the user has not picked one.
            Some(kde_icon_theme().unwrap_or_else(|| "breeze".to_owned()))
        } else {
            gnome_icon_theme().or_else(gtk_icon_theme)
        };
        Self {
            name: name.unwrap_or_else(|| "hicolor".to_owned()),
        }
    }

    /// Resolves an entry's `Icon` key, a theme icon name or an absolute path,
    /// to the files to draw it with on each display scale.
    fn find(&self, icon: &str) -> Option<IconSet> {
        let path = Path::new(icon);
        if path.is_absolute() {
            return path.is_file().then(|| IconSet::single(path.into()));
        }
        IconSet::new(DISPLAY_SCALES.into_iter().filter_map(|scale| {
            let pixels = u32::from(ICON_SIZE * scale);
            self.find_for_scale(icon, scale, pixels)
                .map(|file| (pixels, file))
        }))
    }

    /// The file to draw `icon` with at `ICON_SIZE` on a display of `scale`,
    /// `pixels` device pixels wide: the theme's design for that size, unless
    /// it is a bitmap smaller than that (themes without the size hand back the
    /// closest one, which can be smaller). Then a larger one, to scale down.
    fn find_for_scale(&self, icon: &str, scale: u16, pixels: u32) -> Option<Arc<Path>> {
        let lookup = |size: u16, scale: u16| {
            freedesktop_icons::lookup(icon)
                .with_theme(&self.name)
                .with_size(size)
                .with_scale(scale)
                .with_cache()
                .find()
        };
        let designed = lookup(ICON_SIZE, scale);
        let is_big_enough =
            |file: &Path| is_vector(file) || bitmap_size(file).is_some_and(|size| size >= pixels);
        if designed.as_deref().is_some_and(is_big_enough) {
            return designed.map(Into::into);
        }
        let larger = u16::try_from(pixels * 2).unwrap_or(u16::MAX);
        lookup(larger, 1)
            .filter(|file| is_big_enough(file))
            .or(designed)
            .map(Into::into)
    }
}

fn is_vector(file: &Path) -> bool {
    file.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("svg") || extension.eq_ignore_ascii_case("svgz")
    })
}

/// The shorter side of a bitmap, read from its header.
fn bitmap_size(file: &Path) -> Option<u32> {
    image::image_dimensions(file)
        .ok()
        .map(|(width, height)| width.min(height))
}

/// The icon theme picked in Plasma's settings.
fn kde_icon_theme() -> Option<String> {
    let kdeglobals = fs::read_to_string(config_home()?.join("kdeglobals")).ok()?;
    ini_value(&kdeglobals, "Icons", "Theme")
}

/// The icon theme in GNOME's settings, which other desktops' settings tools
/// often set too.
///
/// Not `freedesktop_icons::default_theme_gtk`: that returns the theme's
/// display name (`Breeze Dark`), and lookups need its directory (`breeze-dark`).
fn gnome_icon_theme() -> Option<String> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    icon_theme_from_gsettings(&String::from_utf8_lossy(&output.stdout))
}

/// Reads the theme out of `gsettings get` output, a quoted string such as
/// `'breeze-dark'`.
fn icon_theme_from_gsettings(output: &str) -> Option<String> {
    trimmed(output.trim().trim_matches('\'')).map(String::from)
}

/// The icon theme in the GTK settings files, where compositors without a
/// settings daemon (Sway, Hyprland, niri) keep it.
fn gtk_icon_theme() -> Option<String> {
    let config_home = config_home()?;
    ["gtk-4.0", "gtk-3.0"].into_iter().find_map(|gtk| {
        let settings = fs::read_to_string(config_home.join(gtk).join("settings.ini")).ok()?;
        ini_value(&settings, "Settings", "gtk-icon-theme-name")
    })
}

fn config_home() -> Option<PathBuf> {
    non_empty_var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| non_empty_var("HOME").map(|home| PathBuf::from(home).join(".config")))
}

/// Reads `key` from `[group]` of an INI-style file such as `kdeglobals`.
fn ini_value(contents: &str, group: &str, key: &str) -> Option<String> {
    let mut in_group = false;
    for line in contents.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            in_group = name == group;
        } else if in_group
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return trimmed(value).map(String::from);
        }
    }
    None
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
        let icons = IconTheme {
            name: "hicolor".to_owned(),
        };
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
        let icons = IconTheme {
            name: "hicolor".to_owned(),
        };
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

    #[test]
    fn reads_the_icon_theme_from_kdeglobals() {
        let kdeglobals = "[General]\nTheme=ignored\n\n[Icons]\nTheme=Papirus-Dark\n\n[KDE]\n";
        assert_eq!(
            ini_value(kdeglobals, "Icons", "Theme").as_deref(),
            Some("Papirus-Dark")
        );
        assert_eq!(ini_value("[General]\nTheme=x\n", "Icons", "Theme"), None);
    }

    #[test]
    fn reads_the_icon_theme_from_gtk_settings() {
        let settings = "[Settings]\ngtk-theme-name=Breeze\ngtk-icon-theme-name = breeze-dark\n";
        assert_eq!(
            ini_value(settings, "Settings", "gtk-icon-theme-name").as_deref(),
            Some("breeze-dark")
        );
    }

    #[test]
    fn keeps_the_directory_name_gsettings_prints() {
        assert_eq!(
            icon_theme_from_gsettings("'breeze-dark'\n").as_deref(),
            Some("breeze-dark")
        );
        assert_eq!(icon_theme_from_gsettings("''\n"), None);
    }
}
