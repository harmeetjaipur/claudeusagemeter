# Claude Usage Meter

A small tray widget that shows how much of your Claude subscription limits you have used.

Unofficial. Not affiliated with or endorsed by Anthropic.

<p>
  <img src="docs/popup.png" width="320" alt="Details popup showing 38% of the 5-hour limit used, a pace marker, a projection, a 24-hour trend and the 7-day limit">
  <img src="docs/popup-near-limit.png" width="320" alt="Details popup near the limit, in amber, warning that the limit will be reached before the window resets">
</p>

The mini window stays on top of your other windows:

<p><img src="docs/mini.png" width="170" alt="Mini window showing 5-hour and 7-day usage as two small bars"></p>

Screenshots use sample data.

## Download

**[Get the latest installer from the Releases page](https://github.com/harmeetjaipur/claudeusagemeter/releases/latest)**

| System | File to download |
| --- | --- |
| Windows | the file ending in `-setup.exe` |
| macOS | the file ending in `.dmg` |
| Linux | the file ending in `.AppImage` or `.deb` |

The installers are not code-signed yet, so Windows SmartScreen or macOS Gatekeeper will warn the first time you run one. Only Windows has been tested so far.

## Setup

1. Install and start Claude Usage Meter.
2. Click **Connect to Claude Code** in the window that opens.
3. Send any message in Claude Code. Your numbers appear after the first reply.

You need a Claude Pro, Max or Ultra subscription and Claude Code.

Upgrading from version 0.1, when the app was called Usage Tray? Uninstall Usage Tray first, then install this and click **Connect to Claude Code** once. Your settings and history carry over.

## What you get

- **Tray icon** with your 5-hour usage as a coloured number.
- **Mini window**: a tiny always-on-top strip with each limit. Drag it anywhere; double-click it for details.
- **Details popup** (click the tray icon): usage against how much of the window has passed, an estimate of whether you will hit the limit before it resets, a trend chart, and every other limit with its countdown.

Numbers update whenever Claude Code gets a reply, so they are as fresh as your last Claude Code activity.

## Privacy

- No login, no access to your Claude account or tokens.
- The app makes no network requests. No telemetry, no auto-updater.
- It stores only your usage percentages and reset times, in `~/.claude-usage-meter/`.
- Setup changes one entry (`statusLine`) in `~/.claude/settings.json` and keeps a backup. An existing status line keeps working. **Remove status line setup** in the tray menu undoes it.

Found a security problem? See [SECURITY.md](SECURITY.md) for how to report it privately and how to verify a download.

## Build from source

Needs [Rust](https://rustup.rs) and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/).

```sh
cargo install tauri-cli --version 2.13.0 --locked
cd src-tauri
cargo test
cargo tauri build
```

Installers are written to `src-tauri/target/release/bundle/`.

## Licence

MIT
