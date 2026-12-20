# Claude Usage Meter

A small tray widget that shows how much of your Claude subscription limits you have used.

Unofficial. Not affiliated with or endorsed by Anthropic.

<p>
  <img src="docs/popup.png" width="320" alt="Now tab showing 38% of the 5-hour limit used, a pace marker, a forecast, a trend chart and the 7-day limit">
  <img src="docs/popup-near-limit.png" width="320" alt="Now tab near the limit, in amber, warning that the limit will be reached before the window resets">
</p>

The mini window stays on top of your other windows:

<p><img src="docs/mini.png" width="170" alt="Mini window showing 5-hour and 7-day usage as two small bars"></p>

The Week tab shows when you used Claude and where the weekly limit is heading. The Sessions tab, if you turn it on, shows each live session and what used your limit:

<p>
  <img src="docs/week.png" width="320" alt="Week tab with a heatmap of the hours Claude was used over seven days, the busiest hour, the 7-day limit and a daily budget">
  <img src="docs/sessions.png" width="320" alt="Sessions tab listing three live sessions with their context fullness and cost, and usage shares by project and by model">
</p>

Everything is adjustable in the Settings tab:

<p><img src="docs/settings.png" width="320" alt="Settings tab with switches for start on login, the mini window, notifications, thresholds, session details and a custom status line"></p>

Screenshots use sample data.

## Download

**[Get the latest installer from the Releases page](https://github.com/harmeetjaipur/claudeusagemeter/releases/latest)**

| System | File to download |
| --- | --- |
| Windows | the file ending in `-setup.exe` |
| macOS | the `.dmg` file: `aarch64` for Apple silicon, `x64` for Intel |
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
- **Details popup** (click the tray icon). Drag it by its header and resize it from its edges. It shows usage against how much of the window has passed, a forecast from your recent pace of whether you will hit the limit before it resets, a trend chart, and every other limit with its countdown.
- **Notifications** when a limit passes a threshold, when you are on pace to run out soon, and when a busy window resets.
- **Week view**: which hours you used Claude over the last 7 days, where the weekly limit is heading, and a daily budget to make it last.
- **Sessions view** (off until you turn it on): how full each live session's context is, and which projects and models used your limit.
- **Tell Claude when a limit is close** (optional): adds a short note to your prompt near a limit so Claude can plan around it.
- **ChatGPT usage** (if you use Codex): your ChatGPT plan's limits appear under their own heading, in the mini window, the Week view and notifications. See [ChatGPT usage](#chatgpt-usage).
- **CPU, GPU, memory and internet use** (off until you turn them on): this computer's readings on the Now tab and in the mini window. Switch each one on under **Settings → This computer**. GPU use is that of your busiest graphics processor, as in Task Manager; it is available on Windows, and on Linux with an AMD GPU. Internet use is the current download and upload speed of your busiest network adapter, so it includes traffic on your local network.
- **Settings**: start on login, thresholds, which notifications you get, your own status line text.
- **For scripts**: `--json` and `--check` commands and plain JSON files. See [docs/DATA.md](docs/DATA.md).

Numbers update whenever Claude Code gets a reply, so they are as fresh as your last Claude Code activity.

## ChatGPT usage

If you use [Codex](https://github.com/openai/codex) signed in with your ChatGPT account, the meter also shows your ChatGPT plan's limits (for example the Plus 7-day limit), the same figures Codex's `/status` shows. Nothing to set up: they appear after your next Codex reply. Turn them off under **Settings → ChatGPT**.

Codex records these figures in its session logs after each reply, and the meter reads them from there, so they are as fresh as your last Codex activity. Chats in the ChatGPT app or website leave no record on your computer, so the meter cannot see them on their own; it shows only what your plan's Codex limits report. Codex used with an API key has no plan limits to show.

## Privacy

- No login, no access to your Claude account or tokens.
- The app makes no network requests. No telemetry, no auto-updater.
- It stores only your usage percentages and reset times, in `~/.claude-usage-meter/`.
- If you turn on **Record session details**, it also stores each session's project folder name (not the path), model, context fullness and cost. Turning it off deletes them. It never reads your conversations.
- For ChatGPT usage it opens the end of Codex's newest session logs in `~/.codex/sessions/` (or `$CODEX_HOME`). Those logs also hold your Codex conversations; the meter parses only the lines that carry usage figures. It keeps the percentages, reset times and plan name, and nothing else from those logs. It never opens Codex's sign-in file.
- The CPU, GPU, memory and internet readings are totals for the whole computer. Windows lists GPU use per program, so the meter adds those figures up and keeps only one overall percentage; it does not look at which programs, sites or connections are behind any reading. It saves none of these readings, and takes none while the switches are off.
- Setup changes one entry (`statusLine`) in `~/.claude/settings.json` and keeps a backup. An existing status line keeps working. **Remove status line setup** in the tray menu undoes it. **Tell Claude when a limit is close** adds one more entry (a `UserPromptSubmit` hook) and removes it when switched off.
- **Start when I log in** adds the app to your system's startup list (the registry Run key on Windows, a LaunchAgent on macOS, an autostart file on Linux).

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
