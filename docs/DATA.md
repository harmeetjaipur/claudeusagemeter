# Data and command line

Everything Claude Usage Meter knows is in plain JSON files in `~/.claude-usage-meter/` (on Windows, `%USERPROFILE%\.claude-usage-meter\`). Other tools are welcome to read them. Times are Unix seconds; percentages run from 0 to 100.

## Files

| File | What it holds |
| --- | --- |
| `usage.json` | The latest reading: `{"captured_at": 1796600000, "rate_limits": {"five_hour": {"used_percentage": 42, "resets_at": 1796610000}, ...}}`. Rewritten on every Claude Code reply. |
| `history.json` | Past readings per limit, kept for 8 days: `{"five_hour": [[time, percent], ...]}`. |
| `settings.json` | Your settings. |
| `sessions.json` | Only when **Record session details** is on. Per session, under the first 12 characters of Claude Code's session id: project folder name, model, context fullness, cost. Per day: points of the 5-hour limit used by each project and model. Sessions are kept for 24 hours and daily totals for 14 days. The shares are approximate: when several sessions report at the same moment, a little can go uncounted. Turning the setting off deletes the file. |
| `alerts.json` | Which notifications have already been shown, so none repeats (including, with session details on, the short session ids already warned about). |
| `app.lock` | Stops a second copy from starting. |

The limit names under `rate_limits` are whatever Claude Code reports, so new kinds of limit appear without an update.

### ChatGPT limits

With **Show ChatGPT usage** on (the default), the app also reads the newest `token_count` record from Codex's session logs (`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, or under `$CODEX_HOME`). Those logs also hold your Codex conversations; only the lines carrying `rate_limits` are parsed, and only the percentages, reset times and plan name are kept, as readings in `history.json`, under keys starting `chatgpt_`: `chatgpt_five_hour`, `chatgpt_seven_day`, or `chatgpt_<minutes>m` for other window lengths. In `--json` output every limit has a `provider` (`claude` or `chatgpt`), its own `captured_at` and `stale` flag, and a top-level `chatgpt` object gives the plan and when Codex last reported.

### This computer's readings

CPU, GPU, memory and internet use (off by default; `show_cpu`, `show_gpu`, `show_memory` and `show_network` in `settings.json`) are shown live only. They are not written to any file and are not part of `--json`.

## Commands

Run the program with one of these instead of opening the window. Nothing here uses the network.

| Command | What it does |
| --- | --- |
| `--json` | Prints the current limits, forecasts and 24-hour history as JSON. |
| `--check [percent]` | Prints a one-line summary. Exit code `0` fine, `1` on pace to run out before the reset, `2` at or over the threshold (default: your critical level), `3` no fresh data from Claude Code. ChatGPT limits count too while they are switched on and reported in the last 10 minutes. |
| `--prompt-hook` | What the **Tell Claude when a limit is close** setting runs. Considers Claude's limits only. Prints a short note only when a limit is past your warning level or about to run out (within a tenth of its window: 30 minutes for the 5-hour limit). |
| `--hook` | What Claude Code's status line runs. Reads Claude Code's status JSON on standard input. |
| `--install-hook`, `--uninstall-hook` | The same as **Connect to Claude Code** and **Remove status line setup**. |

Example, stopping a script before heavy work when usage is high:

```sh
claude-usage-meter --check 80 || echo "Claude usage is high, skipping the batch job"
```

On Windows the program has no console of its own, so its output shows only when captured or piped, for example `claude-usage-meter.exe --json | more`.

## Status line text

With no other status line set up, the meter prints its own. **Status line text** in Settings replaces it with your wording. `{five_hour}` becomes that limit's percentage and `{five_hour_reset}` the time until it resets; any limit name from `usage.json` works the same way. A name with no data shows `--`.

```
{five_hour}% · resets in {five_hour_reset} · week {seven_day}%
```
