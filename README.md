# Usage Tray

See your Claude Code usage limits in the Windows taskbar.

A ring next to the clock fills as you use your 5-hour window. Click it to see both the
5-hour and weekly limits and when each one resets.

- One 7 MB download. No runtime, no admin rights.
- About 4 MB of RAM. No CPU use between updates.
- Works with Claude Pro and Max subscriptions signed in to Claude Code.

## Install

1. Download the latest `UsageTray-x.y.z.exe` from [Releases](https://github.com/owaish3301/usage-tray/releases/latest) and run it.
2. Click **Install**.

That's it. Usage Tray adds itself to the Start menu and starts with Windows (you can turn
that off). The icon appears next to the clock.

**Not signed in to Claude Code?** Run `claude` in a terminal and sign in once. Usage Tray
picks it up automatically.

Prefer not to install? Click **Run without installing** in the setup window.

### Scripted install

```
UsageTray-x.y.z.exe --install                 # install, start with Windows, launch
UsageTray-x.y.z.exe --install --no-autostart  # don't start with Windows
UsageTray-x.y.z.exe --install --no-launch     # install only
```

## Using it

| Action | What happens |
|---|---|
| Look at the icon | Ring and number show your 5-hour usage (or weekly; see Settings) |
| Hover | Tooltip with both limits and reset times |
| Click | Usage panel |
| Right-click | Refresh, Settings, Quit |
| Open "Usage Tray" from Start | Opens Settings |

### Settings

- **Style:** ring with number, ring only, or a colored badge
- **Shows:** 5-hour, weekly, or whichever is higher
- **Colors:** Classic, Ocean, Minimal
- **Thresholds:** where the color turns to warning and to critical
- **Notifications:** at 50%, 75%, 90%, and optionally when the 5-hour window resets
- **Start with Windows**, **background check** interval, **animation**
- **Install updates automatically** (on by default) and **Check for updates**

## Updates

The installed app checks this repository's latest release a couple of minutes after it
starts and every 6 hours after that. When there's a newer version it downloads it, checks
it against the release's `SHA256SUMS.txt`, and installs it in place. Your settings are kept,
and a notification tells you it updated. A download that doesn't match its checksum is
thrown away.

Turn this off in Settings to only update when you click **Check for updates**.

## How it gets your usage

Usage Tray reads the sign-in Claude Code already saved on your PC
(`%USERPROFILE%\.claude\.credentials.json`) and asks Anthropic's usage endpoint for your
numbers. It never changes or refreshes your sign-in, and your sign-in is sent only to
Anthropic. The only other network request is the update check to GitHub, which sends
nothing about you beyond the app version.

It checks for new numbers:

- when Claude Code writes to its session logs (at most once a minute),
- when you open the panel,
- every 10, 20 or 60 minutes as a fallback, which also catches usage from claude.ai.

It pauses while your PC is locked.

> The usage endpoint isn't publicly documented by Anthropic and may change. Usage Tray is
> not affiliated with Anthropic.

## Uninstall

Windows Settings → Apps → Installed apps → **Usage Tray** → Uninstall.

This removes the app, its Start menu entry, its settings, its log and the start-with-Windows entry.

## Troubleshooting

Installs, updates, uninstalls and app starts are logged to `%LOCALAPPDATA%\UsageTray\log.txt`
(kept under 256 KB). It sits outside the install folder, so it survives if that folder goes
missing.

## Build from source

Requires Rust (stable, MSVC toolchain) on Windows.

```
cargo build --release
```

The executable is `target/release/usage-tray.exe`. To regenerate the app icon after changing
`src/icon.rs`:

```
target\release\usage-tray.exe --write-ico assets\app.ico
cargo build --release
```

`usage-tray.exe --preview out.bmp` renders a sheet of tray icon styles for review.

### Project layout

| Path | What |
|---|---|
| `src/main.rs` | App state, fetching, refresh logic, tray, panel, settings |
| `src/icon.rs` | Tray icon and app icon rendering |
| `src/install.rs` | Install, update in place, uninstall |
| `src/update.rs` | Automatic updates from GitHub Releases |
| `src/log.rs` | Install and update log |
| `src/win.rs` | Win32 helpers (registry, single instance, windows) |
| `ui/app.slint` | Panel, Settings and Setup windows |

## Publishing a release

1. Bump `version` in `Cargo.toml` and write the notes in `release-notes/v<version>.md`.
2. Commit, then push a matching tag:

   ```
   git tag v<version>
   git push origin v<version>
   ```

GitHub Actions (`.github/workflows/release.yml`) tests, builds and publishes the release with
`UsageTray-<version>.exe` and `SHA256SUMS.txt`. It stops if the tag doesn't match `Cargo.toml`.
Without a notes file it uses GitHub's generated notes. Running the workflow by hand from the
Actions tab only builds and uploads the files as an artifact, without releasing.

To publish from your own machine instead: `.\scripts\release.ps1` (optionally `-NotesFile path`).

Installed copies pick a release up within 6 hours. Both files must be attached, or the updater
skips the release.

## Known limitations

- **Not code-signed.** Windows SmartScreen shows "Windows protected your PC" the first time.
  Click **More info → Run anyway**. Signing needs a code-signing certificate.
- Windows 10 and 11 only.
