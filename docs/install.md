# Installing Hermit

Hermit runs on **Linux (Wayland only, no X11)**, **macOS on Apple silicon** and **Windows (x64)**.

- [Download](#download)
- [Linux](#linux)
- [macOS](#macos)
- [Windows](#windows)
- [First start](#first-start)
- [Updating](#updating)
- [Uninstalling](#uninstalling)
- [Verifying a download](#verifying-a-download)

## Download

Get the installer for your platform from GitHub:

- **[Latest release](https://github.com/msvdaamen/hermit/releases/latest)**: the stable version. Pick this one unless you want to try what's new.
- **[Nightlies](https://github.com/msvdaamen/hermit/releases)**: built every night from `main` when the code changed, and marked as pre-releases. They have the newest features and the newest bugs.

Each release lists these downloads (`<version>` is the release's version, like `0.2.0`):

| Platform | File |
| --- | --- |
| Arch Linux, CachyOS, Manjaro | `hermit-<version>-linux-x86_64.pkg.tar.zst` |
| Debian, Ubuntu | `hermit-<version>-linux-x86_64.deb` |
| Fedora, openSUSE | `hermit-<version>-linux-x86_64.rpm` |
| Other Linux | `hermit-<version>-linux-x86_64.tar.gz` |
| macOS (Apple silicon) | `Hermit-<version>-macos-arm64.dmg` |
| Windows | `Hermit-<version>-windows-x64-setup.exe` |
| Windows, without installing | `Hermit-<version>-windows-x64-portable.zip` |

Every Linux download also comes as an `aarch64` build (`…-linux-aarch64…`) for ARM machines.

## Linux

Hermit needs a **Wayland** session. It does not run on X11.

Install the package for your distribution from the folder you downloaded it to:

```sh
# Arch Linux, CachyOS, Manjaro
sudo pacman -U hermit-<version>-linux-x86_64.pkg.tar.zst

# Debian, Ubuntu
sudo apt install ./hermit-<version>-linux-x86_64.deb

# Fedora, openSUSE
sudo dnf install ./hermit-<version>-linux-x86_64.rpm
```

On any other distribution, unpack the tarball into `/`:

```sh
sudo tar -xzf hermit-<version>-linux-x86_64.tar.gz -C / --strip-components=1 --no-overwrite-dir
```

The binary is built on Ubuntu 22.04, so it runs on any distribution with glibc 2.35 or newer. It needs `libxkbcommon`, the Wayland client library and a Vulkan loader with working Vulkan drivers; the packages pull these in for you, the tarball doesn't.

Every Linux download installs the same files:

- `/usr/bin/hermit`, the app
- `/usr/share/applications/dev.hermit.Hermit.desktop`, its entry in your app menu
- `/usr/share/icons/hicolor/scalable/apps/dev.hermit.Hermit.svg`, its icon

To start Hermit the first time, open it from your app menu or run `hermit`. Its setup asks whether to start it when you log in; you can change that later under **Start at login** in Hermit Settings, or in your desktop's autostart settings (on KDE: System Settings → Autostart).

### What your desktop needs

- **The hotkey** goes through the XDG desktop portal (`GlobalShortcuts`). KDE Plasma and GNOME support it, as do other desktops whose portal implements it. Make sure `xdg-desktop-portal` and your desktop's portal backend are installed (most desktops install them by default).
- **The tray icon** needs a StatusNotifierItem host. KDE Plasma has one built in; on GNOME, install the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/). Without a tray, Hermit still works through its hotkey.

## macOS

Hermit runs on Macs with Apple silicon (M1 or newer), on macOS 11 Big Sur or later.

1. Open `Hermit-<version>-macos-arm64.dmg` and drag **Hermit** to **Applications**.
2. Open Hermit from Applications. Hermit isn't notarized by Apple yet, so macOS blocks it the first time.
3. Open **System Settings → Privacy & Security**, scroll down to the message about Hermit and click **Open Anyway**, then confirm.

When Hermit first starts, its setup asks whether to start it when you log in. You can change this later under **Start at login** in Hermit Settings, or in **System Settings → General → Login Items**.

## Windows

1. Run `Hermit-<version>-windows-x64-setup.exe`. The installer isn't code-signed yet, so SmartScreen warns about it: click **More info → Run anyway**.
2. Follow the installer. It installs for your account only, so it doesn't need administrator rights. When it finishes, Hermit starts and its setup asks whether to start it when you sign in. You can change this later under **Start at sign-in** in Hermit Settings.

Hermit installs to `%LOCALAPPDATA%\Programs\Hermit` and adds itself to the Start menu.

If you'd rather not install anything, unpack `Hermit-<version>-windows-x64-portable.zip` anywhere and run `hermit.exe`. The portable version doesn't add a Start menu entry, and starts when you sign in only if you choose that in its setup or settings. Move its folder and it can no longer start at sign-in; turn the setting off and on again to fix that.

## First start

The first time Hermit starts, it opens a short setup: choose the hotkey, choose whether Hermit starts when you log in, and try the hotkey. Nothing changes until you finish it, apart from the hotkey; close it early and it opens again the next time Hermit starts. After that Hermit runs in the background with no window, and shows its icon in the system tray (the notification area). Press the hotkey to open the launcher:

| Platform | Hotkey |
| --- | --- |
| Linux | `Super+Space` (suggested; your desktop may ask you to confirm it) |
| macOS | `Option+Space` |
| Windows | `Alt+Space` (this replaces Windows' own Alt+Space window menu) |

To change the hotkey, open Hermit Settings (type "settings" in the launcher) and go to **General**. On macOS and Windows, click the hotkey and press the new keys. On Linux your desktop keeps the shortcut: **Change…** opens its own dialog, or change it in its shortcut settings (on KDE: System Settings → Shortcuts → Hermit).

Type to search your apps, then press `Enter` to open one. Press the hotkey again, `Escape`, or click away to close the launcher. You can also left-click the tray icon to open it, and right-click it to quit.

Only one Hermit runs at a time, so starting it again while it's running does nothing.

Release and nightly builds report crashes, errors and performance data to Sentry. What you type is never sent. You can turn this off in Hermit Settings: type "settings" in the launcher. See [Telemetry](../README.md#telemetry) for exactly what is sent.

## Updating

Hermit doesn't update itself yet. Download the newer version and install it the same way, over the old one:

- **Linux:** install the newer package with the same command. For the tarball, unpack it over the old files.
- **macOS:** quit Hermit, then drag the new version to Applications and replace the old one.
- **Windows:** run the newer installer. It stops a running Hermit before updating.

A nightly counts as older than the release it leads up to, so installing that release over the nightly upgrades it.

## Uninstalling

**Linux:** turn off **Start at login** in Hermit Settings first, or delete `~/.config/autostart/dev.hermit.Hermit.desktop` afterwards, so your desktop doesn't try to start Hermit after it's gone.

```sh
# Arch Linux, CachyOS, Manjaro
sudo pacman -R hermit

# Debian, Ubuntu
sudo apt remove hermit

# Fedora, openSUSE
sudo dnf remove hermit

# Tarball
sudo rm /usr/bin/hermit \
  /usr/share/applications/dev.hermit.Hermit.desktop \
  /usr/share/icons/hicolor/scalable/apps/dev.hermit.Hermit.svg
```

**macOS:** turn off **Start at login** in Hermit Settings (or delete `~/Library/LaunchAgents/dev.hermit.Hermit.plist`), quit Hermit from its tray icon, and move Hermit from Applications to the Trash.

**Windows:** open **Settings → Apps → Installed apps**, find Hermit and choose **Uninstall**. For the portable version, quit Hermit and delete its folder.

Uninstalling leaves your settings, and the history of what you opened that Hermit ranks results by, behind. To remove them too, delete:

- **Linux:** `~/.config/hermit` and `~/.local/share/hermit`
- **macOS:** `~/Library/Application Support/Hermit`
- **Windows:** `%APPDATA%\Hermit`

## Verifying a download

Every release has a `SHA256SUMS` file with the checksum of each download. Download it to the same folder as your installer, then check it:

```sh
# Linux
sha256sum --check --ignore-missing SHA256SUMS

# macOS
grep Hermit-<version>-macos-arm64.dmg SHA256SUMS | shasum -a 256 --check
```

Each file you downloaded should print `OK`. On Windows, run this in PowerShell and compare the result with the file's line in `SHA256SUMS`:

```powershell
Get-FileHash .\Hermit-<version>-windows-x64-setup.exe -Algorithm SHA256
```
