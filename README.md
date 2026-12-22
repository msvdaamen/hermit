# Hermit

A fast, keyboard-driven launcher for **Linux (Wayland), macOS and Windows**, inspired by [Raycast](https://www.raycast.com/).

Raycast is a great productivity tool, but it doesn't run on Linux. Hermit aims to bring the same experience to every platform: press a hotkey, type a few characters, and get things done without reaching for the mouse.

> **Status:** early development. Hermit runs in the background with a tray icon, and a global hotkey toggles the launcher: a translucent, blurred window that fuzzy-searches your installed applications and opens the one you pick. As you type, the results you open often and recently rank first, and a calculator answers sums, unit and currency conversions, time zones and dates inline. Everything else listed under [Goals](#goals) is planned, not yet built.

## Goals

- **Instant command palette:** a global hotkey opens a search bar that appears immediately and gets out of the way just as fast.
- **App launcher:** fuzzy-search and launch installed applications (`.desktop` entries on Linux, `.app` bundles on macOS, Start menu entries on Windows).
- **Built-in commands:** calculator, clipboard history, file search, window management, system actions (lock, sleep, restart, etc.).
- **Extensions:** a way to add your own commands and integrations.
- **Native feel on every platform:** one codebase, GPU-accelerated UI, and low memory use.

## Install

Download the installer for your platform from the [latest release](https://github.com/msvdaamen/hermit/releases/latest), or the newest [nightly](https://github.com/msvdaamen/hermit/releases) for what's on `main`:

- **Arch Linux, CachyOS, Manjaro:** `sudo pacman -U hermit-<version>-linux-x86_64.pkg.tar.zst`
- **Debian, Ubuntu:** `sudo apt install ./hermit-<version>-linux-x86_64.deb`
- **Fedora, openSUSE:** `sudo dnf install ./hermit-<version>-linux-x86_64.rpm`
- **macOS (Apple silicon):** open `Hermit-<version>-macos-arm64.dmg` and drag Hermit to Applications.
- **Windows:** run `Hermit-<version>-windows-x64-setup.exe`.

The macOS app isn't notarized and the Windows installer isn't code-signed yet, so both warn the first time. The [installation guide](docs/install.md) explains how to get past that, and covers other Linux distributions, the first start, updating, uninstalling and checking a download. Release and nightly builds report to Sentry; see [Telemetry](#telemetry).

## Tech stack

- **[Rust](https://www.rust-lang.org/)** (edition 2024)
- **[GPUI](https://www.gpui.rs/)**, the GPU-accelerated UI framework from the Zed editor
- **[gpui-kit](https://github.com/longbridge/gpui-kit)**, a component library on top of GPUI (inputs, lists, dialogs, theming)

## Getting started

### Prerequisites

- A recent stable Rust toolchain (install with [rustup](https://rustup.rs/))
- **Linux:** GPUI's system dependencies (Vulkan drivers, `libxkbcommon`, Wayland development headers). Hermit runs on Wayland only; X11 is not supported. See the [Zed Linux build docs](https://github.com/zed-industries/zed/blob/main/docs/src/development/linux.md) for the exact package list for your distro.
- **macOS:** Xcode and the Xcode command line tools
- **Windows:** the MSVC toolchain (Visual Studio Build Tools with the "Desktop development with C++" workload)

### Setup

The first time Hermit starts it opens a setup window: a welcome, then the hotkey and whether Hermit starts when you log in, then a prompt to try the hotkey. Nothing is committed until the user finishes the last step (with Finish, or by pressing the hotkey there): only then does Hermit add itself to the platform's login items, if they chose to, and record `onboarded` in `settings.json`. The hotkey is the exception, since the last step asks them to try it. Closing the window earlier changes nothing, so setup opens again on the next start. Start at login begins on for a first run, and otherwise as the system has it, so going through setup again does not undo an earlier choice. Neither the packages nor the Windows installer register Hermit to start at login themselves; setup is the one place that asks. Both choices are also in Hermit Settings → General.

### Starting at login

Hermit starts at login the way each platform does it, and reads the setting back from there, so turning it off in the system's own settings shows in Hermit too:

- **Linux:** an entry in `~/.config/autostart/dev.hermit.Hermit.desktop` that starts the running executable; turning it off removes it. Desktops list it in their own autostart settings, and an entry they turned off (`Hidden=true`, or GNOME's `X-GNOME-Autostart-enabled=false`) counts as off. The packages install no autostart entry of their own.
- **macOS:** a launch agent, `~/Library/LaunchAgents/dev.hermit.Hermit.plist`. Hermit refuses to add one while it runs from a read-only volume such as its disk image, or from the copy macOS translocates a quarantined app to, whose paths disappear. On macOS 13 and later, turning Hermit off under Login Items keeps the file but disables it, so Hermit asks `SMAppService` for its status too; only System Settings can turn it back on, so Hermit opens it there.
- **Windows:** the `Hermit` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, which the uninstaller removes. Turning it off in Task Manager's Startup apps counts as off.

### Global hotkey

Hermit starts in the background with no window. Press the hotkey to open the launcher, and press it again, hit `Escape`, or click away to close it. If it closes because another window took focus, or because you clicked away, your search is kept for 15 seconds: open the launcher again and type on.

- **Linux:** the shortcut is registered through the XDG desktop portal (`GlobalShortcuts`). Hermit suggests `Super+Space`. Your desktop may ask you to confirm it. To change it, use Change… in setup or Hermit Settings, which opens the desktop's own dialog (portal version 2 and later), or the desktop's shortcut settings (on KDE: System Settings → Shortcuts → Hermit); Hermit shows whatever key the desktop reports. The portal identifies apps by their desktop entry. The packages install one; a build run from anywhere else writes `~/.local/share/applications/dev.hermit.Hermit.desktop` on startup, with Hermit's icon in `~/.local/share/icons/hicolor/scalable/apps/` for the desktop to show on Hermit's windows (and removes both again once a package's entry is installed, so it never hides Hermit from the app menu). A binding lasts only as long as the portal runs, so when the portal restarts Hermit binds the shortcut again.
- **macOS:** `Option+Space` by default.
- **Windows:** `Alt+Space` by default. This replaces Windows' own Alt+Space window menu, as PowerToys Run does.

On macOS and Windows you record a different shortcut in setup or Hermit Settings: click the hotkey and press the new keys (Escape cancels). It needs Control, Alt (Option) or Command (Windows key) with the key. While recording, the current hotkey is paused so it can be pressed too; a shortcut another app already has is refused and the old one stays. It is saved as `hotkey` in `settings.json`, such as `"ctrl-alt-space"`.

### Searching

Type to fuzzy-search: the start of a name (`fire` for Firefox), its initials (`vsc` for Visual Studio Code), or other words the app is known by (`browser`). `Up` and `Down` move the selection, `Page Up` and `Page Down` move it a screen at a time, and `Enter` or a click opens the result. `Escape` clears the search, then closes the launcher. With nothing typed, the launcher lists every application by name.

Hermit finds applications the way each platform lists them:

- **Linux:** `.desktop` entries in `$XDG_DATA_HOME/applications` and each `$XDG_DATA_DIRS/applications` (Flatpak exports included), following the Desktop Entry spec: hidden and `NoDisplay` entries, `OnlyShowIn`/`NotShowIn` for other desktops, and entries whose `TryExec` program is missing are left out. Icons come from your icon theme (Plasma's setting on KDE, the GNOME setting elsewhere). Apps marked `Terminal=true` open in the first terminal found: `xdg-terminal-exec`, Konsole, Ptyxis, Console, GNOME Terminal, kitty, Alacritty, foot or WezTerm.
- **macOS:** `.app` bundles in `/Applications`, `/System/Applications` (and their `Utilities` folders) and `~/Applications`. macOS draws each app's icon, as Finder shows it.
- **Windows:** Start menu shortcuts, for all users and for you. Windows draws each shortcut's icon, as Start shows it.

**Known gap (Wayland):** Hermit does not yet pass an activation token to the apps it opens, because GPUI has no public API to request one. A new window usually still gets focus, but an app that is already running (say Firefox, behind other windows) may only flash in the taskbar instead of coming to the front.

Hermit rescans every time the launcher opens, so apps you install or remove show up without a restart.

On Linux, each app Hermit opens gets a systemd scope of its own (`app-hermit-<app id>-<pid>.scope`), as desktops give the apps they start, so stopping Hermit or running out of memory in one app does not take the others down. Where systemd does not manage the session, apps start as before.

### Calculator

Type a calculation and its answer appears above the results; `Enter` or a click copies it and closes the launcher, ready to paste. The calculator answers:

- **Arithmetic and percentages:** `12*7%` (0.84), `200 + 15%` (230), `10% of 200`, `2^64`, `sqrt(2)`.
- **Units:** `5 km in mi`, `30c to f`, `3 weeks in days`, `5 GB to MB`, `100 km/h to mph`.
- **Currencies:** `100 usd in eur`, `$20 to gbp`, using the European Central Bank's daily reference rates (about 30 currencies). Hermit fetches them from the bank the first time you convert money, and again when they are more than six hours old, and keeps the last ones in your cache directory (`~/.cache/hermit/exchange-rates.json` on Linux) so conversions work offline. The request carries nothing about what you typed.
- **Time zones:** `time in tokyo`, `now in london`, `london time`, `3pm in new york`, `9:30 london to pst`. Places are cities from the time zone database, common abbreviations (`EST`, `CET`, `JST`) and some countries. After `time in`, `now in` or a time of day (`3pm in`), a typo or two (`londen`, `parijs`) or the start of a name only one place has (`los ang`) is enough.
- **Dates:** `tomorrow`, `next friday`, `monday in 3 weeks`, `10 days ago`, `2 weeks from friday`.

Arithmetic and conversions are worked out by [fend](https://github.com/printfn/fend). A query needs a digit and an operator or a word such as `in`, `to` or `of` before it counts as a calculation, so searching for `7zip` or `Office 2019` finds the app instead.

### Commands

Beside applications, the launcher lists Hermit's own commands. **Hermit Settings** (found by typing "settings" or "preferences") opens Hermit's settings window; the tray menu opens it too. It has the hotkey and start at login under **General**, [the AI](#ai) under **AI**, and turns [telemetry](#telemetry) off under **Telemetry**. Close it with `Ctrl+W` (`Cmd+W` on macOS); on desktops that leave window decorations to the app, such as GNOME, Hermit draws its own title bar with a close button.

**Format JSON** formats the JSON you have selected in another app, shows it and copies the result: select some, open Hermit and run the command. `Escape` goes back to the search. With nothing selected, it takes the text on the clipboard instead, and also when the selected text does not start like JSON (`{` or `[`) and the text on the clipboard does: on Wayland, text usually stays selected long after you are done with it. When the text has a mistake, Hermit says where, and leaves the clipboard alone. Only the space between values changes, so long numbers, the order of keys and repeated keys stay as they were. On macOS, Hermit needs your permission to read text in other apps (System Settings → Privacy & Security → Accessibility); without it, the command still works with the clipboard.

**Fix Spelling and Grammar** has an AI correct the text you have selected in another app: select some, open Hermit and run the command. It shows the corrected text, and `Enter` closes Hermit and puts it in place of what you selected; until then nothing changes, and `Escape` leaves everything as it was. **Copy** (`Ctrl+Shift+C`, `Cmd+Shift+C` on macOS) copies the corrected text instead. Only mistakes are corrected: the language, wording and formatting stay as they were.

It sends the selected text to the AI provider you chose, Claude or OpenAI, as soon as you run the command, with your own API key, so the provider bills you for it; it does not send more than 10,000 characters at once. With nothing selected, it takes the text on the clipboard instead. It shows you that text first, as it may be a password you copied earlier, and sends it only when you press `Enter`; `Enter` then copies the result.

- **Your clipboard:** the text is pasted for you, which takes the clipboard for a moment, and then what you had copied comes back, files and images included. Hermit leaves the clipboard empty when it cannot put it back whole, or when a password manager marked it as secret: the password would otherwise stay there for good.
- **Linux:** the desktop asks whether Hermit may control the keyboard, which it needs to paste; KDE and GNOME have this. Let it remember that, and it does not ask again. From the first text you replace until Hermit quits, the desktop shows that Hermit may do this, such as with an icon in KDE's system tray; when you end it there, Hermit asks the desktop again the next time. On GNOME, also allow access to the clipboard: without it, the corrected text stays there. What you had copied before the first text you replace is not put back on GNOME. A selection often outlives its use on Wayland, so check in the page that it is the text you mean.
- **macOS:** Hermit needs the same permission as for Format JSON.
- When the text cannot be replaced, a notification says so, and that the corrected text is on the clipboard, for you to paste. macOS asks first whether Hermit may show notifications.

### Tray icon

While Hermit runs, its icon sits in the system tray (the notification area, next to apps like Steam). Left-click it to open the launcher; right-click it for **Open Hermit**, **Settings…** and **Quit**. On Linux the tray needs a StatusNotifierItem host: KDE Plasma has one built in, while GNOME needs the AppIndicator extension.

The icon's source is `assets/icon.svg`. After editing it, re-render the PNG the app embeds and the installers' icons:

```sh
rsvg-convert -w 64 -h 64 assets/icon.svg -o assets/icon.png
rsvg-convert -w 1024 -h 1024 assets/icon.svg -o packaging/macos/icon-1024.png
for size in 16 24 32 48 64 128 256; do rsvg-convert -w $size -h $size assets/icon.svg -o /tmp/hermit-$size.png; done
magick /tmp/hermit-{16,24,32,48,64,128,256}.png packaging/windows/hermit.ico
```

Only one Hermit runs at a time: starting it again while it is running just exits. A development (debug) build on Linux instead stops the running Hermit and takes its place, so `cargo run` always runs the code you just built. It stops only a process whose executable is also named `hermit`, so a stale process id in the lock file never ends an unrelated program. On Linux and macOS, Hermit quits cleanly on `SIGTERM` and `Ctrl+C` (`SIGINT`), flushing its telemetry first.

### AI

Hermit can have Claude or OpenAI work on a text for you, with your own API key. Whatever you have the AI work on goes to the provider you chose, which bills your account there. Set it up in Hermit Settings → AI:

- **Provider:** Claude, unless you choose OpenAI. Each keeps its own API key and model, so you can switch back and forth.
- **API key:** Hermit keeps it in your system's password store and nowhere else: the Secret Service on Linux (GNOME Keyring, KWallet), the Keychain on macOS, the Credential Manager on Windows. It is not in `settings.json`, and is never shown again; you can replace or remove it. Without a password store, the AI does not work. Your system may ask you to unlock the store, or to let Hermit use the key, when you open these settings or have the AI work on something, never when Hermit starts. Hermit lists the provider's models with a key you just saved, so you know right away when it does not work.
- **Model:** the default is Hermit's choice, which moves on to newer models with new versions of Hermit. A model you choose yourself stays.
- **Instructions:** your own words, such as "Use British spelling", added to what every AI command already asks.

All but the key is saved as `ai` in `settings.json`, once you change something.

### Telemetry

Hermit reports to [Sentry](https://sentry.io/): crashes (panics), errors, traces (startup, hotkey and tray registration, opening the launcher, scanning for applications, opening a result, fetching exchange rates, asking an AI), its log lines (linked to those traces), release-health sessions, and metrics (`hermit.launcher.opens`, `hermit.launcher.open.duration`, `hermit.launcher.visible.duration`, `hermit.launcher.item_opens`, `hermit.launcher.answer_copies`, `hermit.apps.discover.duration`). What you type into the launcher is never sent, nor is text you selected in another app or copied, nor the history of what you open, which Hermit keeps on your computer to rank results. Traces and metrics record only the kind of result opened or answer copied, and how many apps were found; a log line about an app that would not open, or a desktop entry that could not be read, names that app's command or entry. A log line about exchange rates that could not be fetched says why, such as a network error; it never includes a query. A trace or log line about asking an AI names the provider and the kind of failure, never your text, the answer, your instructions or your API key. Code records spans and events with [`tracing`](https://docs.rs/tracing); the `hermit-telemetry` crate (`crates/telemetry`) routes them to Sentry, and is the only crate that depends on the Sentry SDK. Metrics go through `hermit_telemetry::metrics`, because `tracing` has no metrics API.

About the machine, Hermit sends the app version, OS and version, and CPU architecture; it does not send the host name or IP address. File paths in log lines and crash reports show the home directory as `~`, so user names are not sent.

Hermit sends to the first DSN it finds:

1. `SENTRY_DSN` at runtime. Set but empty, it turns telemetry off, even in a build with a built-in DSN.
2. `HERMIT_SENTRY_DSN` set at **compile time**:

   ```sh
   HERMIT_SENTRY_DSN=https://<key>@<org>.ingest.<region>.sentry.io/<project> cargo build --release
   ```

Without either, nothing is sent. Nor is anything sent while **Send telemetry** is off in Hermit's settings, or when the settings file is there but cannot be read: it may be where you turned telemetry off. Find the DSN in Sentry under **Settings → Projects → hermit → Client Keys (DSN)**. A DSN can only send events, but anyone with a copy of Hermit can read it out of the binary and send junk to the project. Sentry's per-key rate limits (on the same page) cap the damage; if it gets abused, revoke the key and build with a new one.

Events are tagged with environment `development` in debug builds and `production` in release builds (`SENTRY_ENVIRONMENT` overrides it), and with release `hermit@<version>`. Spans and logs from Hermit's own code are sent at `debug` and above in debug builds, `info` and above in release builds; `error!` events also open Sentry issues. Debug builds send every trace, release builds a random 10% (sampled per trace, so a trace arrives whole or not at all). Errors, crashes, logs and metrics are always sent in full.

`RUST_LOG` controls what is printed to stderr (default `hermit=info`); it does not change what is sent.

To send from a debug build, put a DSN in `.env`: debug builds load it at startup from the working directory or a parent (release builds never do). Copy [`.env.example`](.env.example) to `.env`, which git ignores, and fill it in. Variables already set in your shell take precedence. Use a separate Sentry project for development, or filter by the `development` environment.

### Build and run

```sh
git clone <repo-url> hermit
cd hermit
cargo run
```

For an optimized build:

```sh
cargo build --release
./target/release/hermit
```

### Releasing

[`release.yml`](.github/workflows/release.yml) builds every installer: Linux packages on Ubuntu 22.04 (so the binary runs on any distribution with glibc 2.35 or newer) for x86_64 and aarch64, a macOS app for Apple silicon, and the Windows installer. The Linux packages are built by [nfpm](https://nfpm.goreleaser.com/) from `packaging/linux/nfpm.yaml`, the macOS app by `packaging/macos/package.sh`, and the Windows installer by [Inno Setup](https://jrsoftware.org/isinfo.php) from `packaging/windows/hermit.iss`.

It runs two ways, both from `main`:

- **Nightly**, every night at 03:17 UTC, when the code changed since the last nightly. Nightlies are pre-releases tagged after the newest version out, like `v0.1.1-nightly29862345` (minutes since 1970, so they sort as built); the newest 30 are kept.
- **By hand**, from Actions → Release → Run workflow: `nightly` builds one now, and `auto`, `patch`, `minor` or `major` releases `main` with the last release's version bumped. `auto` bumps by the changes since that release: minor for a `feat`, major for a breaking change, patch for the rest.

The version comes from the tags. `Cargo.toml`'s version stays `0.0.0`; the workflow sets `HERMIT_VERSION`, which Hermit reports to Sentry (as release `hermit@<version>`, in environment `nightly` for nightlies). A build is tagged only once every installer is built, so a failed one leaves no tag.

Each build's release notes list its changes since the build before it on its channel (the last nightly, or the last release), grouped into breaking changes, new, fixes, performance and other changes. They come from the squashed pull requests' [Conventional Commits](https://www.conventionalcommits.org) titles, which the PR title check enforces (see [AGENTS.md](AGENTS.md)); `tools/release` reads them. Every release also carries `changelog.json`, the changes of every version on its channel so far, which the next build adds to.

The `SENTRY_DSN` repository variable (Settings → Secrets and variables → Actions → Variables) is compiled into every build as `HERMIT_SENTRY_DSN`, and a build fails without it.

## Project structure

Hermit is a Cargo workspace. The app is `crates/hermit`: it starts every part and holds the windows. A feature is a crate of its own: it keeps its logic, its state and the rows or controls that show it, and offers the app an `init` and what to draw; the app decides where that goes. A crate shows the others only what it declares `pub`, and may use only what its `Cargo.toml` lists. At the root, `cargo run` runs the app, and `cargo build`, `cargo test` and `cargo clippy` cover every crate in `crates/`; add `--workspace` to include `tools/` too.

```
Cargo.toml         # The workspace: its crates, and every dependency's version
crates/
  hermit/          # The app (the `hermit` binary)
    src/
      main.rs        # Starts every part and ties them together
      launcher/      # The launcher window, toggled by the hotkey, and its result list
      settings.rs    # The settings window, opened by the "Hermit Settings" command or the tray menu
      onboarding.rs  # The setup window shown on the first start: hotkey and start at login
      preferences.rs # What the user chose in settings, kept in a JSON file
      commands.rs    # Hermit's own commands, listed in the launcher beside applications
      termination.rs # Quits cleanly on SIGTERM and SIGINT
    tests/
      layering.rs    # Fails when a crate depends on one it may not use
  search/          # What the launcher searches: the catalog of what each source lists, fuzzy ranking, usage history, and the row that shows an item
  ai/              # Asks Claude or OpenAI to work on a text, with the user's own API key, which it keeps in the system's password store. For features to build on
  selection/       # The text selected in other apps: the primary selection (Wayland), accessibility API (macOS), UI Automation (Windows). Read, and replaced by pasting, for features that work with it
  calculator/      # Answers as you type: arithmetic, units, currencies, time zones and dates, and the row that shows one
  formatter/       # Formats the text selected in another app, or on the clipboard, and the page that shows the result. JSON so far
  writing/         # Has the user's AI correct the text selected in another app, or on the clipboard, and the page that shows the result and puts it in place
  apps/            # Installed apps, found, opened and listed in the launcher: .desktop (Linux), .app (macOS), Start menu (Windows)
  hotkey/          # Global hotkey: XDG portal (Wayland), global-hotkey crate (macOS, Windows), and the control that changes it
  desktop/         # Hermit's place on the desktop: start at login, tray icon, single-instance lock, .desktop entry and connection to the portal (Linux)
  icons/           # Icons drawn sharp at the size they are shown at: image files per size, and the app icons only macOS and Windows can draw
  ui/              # Hermit's look: theme, shared controls (search field, text fields, dropdown, section header, buttons, link, switch, keycaps, scrollbar, title bar, and a page's text, message and status line) and embedded icons
  telemetry/       # tracing subscriber and Sentry
  base/            # Shared by every crate: the app id, the version, Hermit's files, and paths safe to log
tools/
  release/         # Versions and changelog for the release workflow (`cargo run -p hermit-release`)
assets/
  icon.svg         # App and tray icon (source)
  icon.png         # 64px render of icon.svg, embedded in the binary
packaging/
  linux/           # Desktop entry, nfpm config (deb, rpm, Arch) and tarball script
  macos/           # Hermit.app and .dmg script, and the 1024px icon it is made from
  windows/         # Inno Setup installer script and the .ico
.agents/skills/    # Agent skills for AI coding assistants (gpui-kit guides)
```

Crates depend downwards only, which `crates/hermit/tests/layering.rs` checks: a crate that depends on one it may not use fails the tests, and so does a new crate until that file says which of these it is.

- **The app** (`hermit`) uses the features, and is where they are put together: it gives `search` its sources (the one `apps` offers, and Hermit's commands, its own and the ones `formatter` and `writing` offer), gives `hotkey` the saved shortcut and saves the one the user records, tells the launcher what to call right before it opens (`selection` notes which app the user is in), and puts the rows of `search` and `calculator` in the launcher's list.
- **Features** (`search`, `apps`, `calculator`, `formatter`, `hotkey`, `writing`) do not use the app, nor one another, with one exception: a feature with items for the launcher uses `search` to say what they are and what opening one does, as `apps` does. Opening one may fail with a reason the launcher shows, or show a page that tells the launcher when to go back or close; a feature that knows its items changed asks `search` to rescan them. `search` uses no feature, and knows no source by name.
- **Services** (`ai`, `desktop`, `selection`) are used by the features: on Linux `hotkey` and `selection` reach the portal through `desktop`, which names Hermit to it by the entry it installs, a feature that works with the text selected in another app reads and replaces it through `selection`, and one that has an AI work on a text asks `ai`, which the app gives the user's choice of AI.
- **Foundations** (`ui`, `icons`, `telemetry`, `base`) are used by anything, and use nothing above them.

## Contributing

The project is still taking shape, so ideas, issues, and pull requests are welcome. Title a pull request as a [Conventional Commit](https://www.conventionalcommits.org) (`feat: search files`, `fix(tray): keep the icon`): it becomes the squashed commit, and the release notes are made from it. See [AGENTS.md](AGENTS.md). Before submitting code, please run:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
