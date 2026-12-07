# Usage Tray

A small tray widget that shows how much of your Claude subscription limits you have used: the 5-hour window, the 7-day window, and any other limit Claude Code reports.

Unofficial. Not affiliated with or endorsed by Anthropic.

## What you get

- **Tray icon** with the 5-hour percentage, coloured green, amber or red.
- **Mini window**: a tiny always-on-top strip with both percentages. Drag it anywhere; double-click it for details.
- **Details popup** (click the tray icon): the 5-hour figure up front, a pace marker showing usage against how much of the window has passed, a straight-line estimate of whether you will hit the limit before it resets, a 24-hour trend, and every other limit with its own countdown.

## How it gets the numbers

Claude Code passes your rate-limit usage to its status line command. Usage Tray registers itself as that command, saves the two percentages and reset times to `~/.usage-tray/usage.json`, and the widget reads that file.

- No account login, no token access, no network requests.
- Numbers refresh whenever Claude Code gets a reply, so they are only as fresh as your last Claude Code activity. The widget shows the data's age.
- Requires a Claude Pro, Max or Ultra subscription used through Claude Code.

## Setup

1. Install and start Usage Tray.
2. Right-click the tray icon and choose **Set up Claude Code status line**.
3. Send any message in Claude Code. The numbers appear after the first reply.

If you already have a status line, it keeps working: Usage Tray runs your original command and shows its output. **Remove status line setup** puts everything back. A one-time copy of your Claude settings is kept at `~/.claude/settings.json.usage-tray-backup`.

On Windows 11 the icon may start in the hidden-icons overflow; drag it onto the taskbar to pin it.

## What it reads and writes

| Path | Access | Why |
| --- | --- | --- |
| `~/.usage-tray/` | read and write | latest usage, up to 8 days of past percentages for the trend chart, settings, single-instance lock |
| `~/.claude/settings.json` | read every few seconds; written only when you choose setup or removal | reads only the `statusLine` entry, to show whether the widget is connected; setup and removal change that one entry |

The status line hook receives a larger document from Claude Code (working directory, session id and so on). Only the usage windows under `rate_limits` are kept, and for each only its name, percentage used and reset time. The rest is discarded in memory.

If you had a status line before setup, its command is stored in `~/.usage-tray/settings.json` and run by the hook on every update, the same way Claude Code ran it.

The app's own code makes no network requests, and there is no auto-updater or telemetry. The UI has no third-party JavaScript and is blocked by its content security policy from loading anything remote. The window is drawn by the operating system's web view (WebView2 on Windows, WebKit on macOS and Linux), a system component this project does not control.

Installers are not code-signed yet, so Windows SmartScreen and macOS Gatekeeper will warn on first run. Each release is built by GitHub Actions from the tagged source, with checksums and build provenance attached.

## Build from source

Needs [Rust](https://rustup.rs) and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/) for your platform.

```sh
cargo install tauri-cli --version 2.13.0 --locked
cd src-tauri
cargo test
cargo tauri build
```

## Licence

MIT
