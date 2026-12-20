//! The tray application: tray icon, details popup, and the mini window.

use crate::alerts::{self, format_duration};
use crate::history;
use crate::hook;
use crate::icon::{self, Level};
use crate::sessions;
use crate::system;
use crate::usage::{self, Limit, Settings, Snapshot};
use serde::{Deserialize, Serialize};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_notification::NotificationExt as _;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow, WindowEvent};

const TRAY_ID: &str = "main";
const POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct AppState {
    /// One-off message (for example the result of status line setup).
    notice: Mutex<Option<String>>,
    /// When the popup last hid itself, in milliseconds; see `toggle_popup`.
    popup_hidden_at: AtomicI64,
    /// Set while the first-run popup is open, so it stays up until the user
    /// connects or dismisses it instead of vanishing when focus moves.
    popup_pinned: std::sync::atomic::AtomicBool,
    /// Mini window position waiting to be saved.
    mini_pos_pending: Mutex<Option<(i32, i32)>>,
    /// Size the app last gave the popup (logical pixels). A resize to anything
    /// else was the user dragging a border.
    popup_auto_size: Mutex<Option<(f64, f64)>>,
    /// When the app last resized the popup itself, in milliseconds.
    popup_auto_at: AtomicI64,
    /// Size the user dragged the popup to; while set, the popup stops fitting
    /// itself to its content.
    popup_user_size: Mutex<Option<(f64, f64)>>,
    /// A user size waiting to be saved.
    popup_size_pending: Mutex<Option<(f64, f64)>>,
    /// The tray menu's "Mini window" tick, so Settings can keep it in step.
    mini_item: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
    /// Measures processor, graphics, memory and network use while those are switched on.
    sampler: Mutex<system::Sampler>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn current_snapshot(app: &AppHandle) -> Snapshot {
    let mut snap = usage::load_snapshot();
    snap.hook_installed = hook::is_installed();
    history::enrich(&mut snap, usage::now());
    if snap.error.is_none() {
        snap.error = app.state::<AppState>().notice.lock().unwrap().clone();
    }
    snap
}

/// This computer's readings, for whichever of them are switched on.
fn system_readings(app: &AppHandle, settings: &Settings) -> Vec<system::Reading> {
    app.state::<AppState>().sampler.lock().unwrap().read(settings)
}

fn tooltip_line(l: &Limit, now: i64) -> String {
    match l.resets_at {
        Some(t) if t > now => {
            format!("{}: {}% (resets in {})", l.label, l.used_pct.round() as i64, format_duration(t - now))
        }
        _ => format!("{}: {}%", l.label, l.used_pct.round() as i64),
    }
}

/// What the tray shows for a snapshot: icon text, colour level and tooltip.
fn tray_view(snap: &Snapshot) -> (String, Level, String) {
    let now = usage::now();
    // Limits are ordered 5-hour first, so by default the icon shows the most
    // immediate one; the user can ask for whichever limit is highest instead.
    let primary = if Settings::load().icon_limit == "highest" {
        snap.limits.iter().max_by(|a, b| a.used_pct.total_cmp(&b.used_pct))
    } else {
        snap.limits.first()
    };
    let (text, level) = match primary {
        Some(l) => {
            let level = if l.used_pct >= snap.thresholds.crit {
                Level::Crit
            } else if l.used_pct >= snap.thresholds.warn {
                Level::Warn
            } else {
                Level::Ok
            };
            ((l.used_pct.round() as i64).to_string(), level)
        }
        None => ("--".to_string(), Level::Unknown),
    };
    let mut tooltip = String::from(if snap.chatgpt.is_some() { "Claude and ChatGPT usage" } else { "Claude usage" });
    if snap.limits.is_empty() {
        tooltip.push_str("\nNo data yet");
    }
    // Tray tooltips are short on Windows, so list at most four limits.
    for l in snap.limits.iter().take(4) {
        tooltip.push('\n');
        tooltip.push_str(&tooltip_line(l, now));
    }
    if snap.stale && primary.is_some() {
        tooltip.push_str("\n(not updated recently)");
    }
    (text, level, tooltip)
}

const POPUP_WIDTH: f64 = 320.0;

/// Widen the mini window for the number of limits being shown, so extra limits
/// (for example a per-model weekly limit) get their own cell, as does each of
/// this computer's readings. The popup sizes itself through `fit_popup`.
fn resize_windows(app: &AppHandle, limit_count: usize) {
    let s = Settings::load();
    let system_count = [s.show_cpu, s.show_gpu && crate::gpu::available(), s.show_memory, s.show_network].into_iter().filter(|on| *on).count();
    let shown = limit_count.clamp(2, 5) + system_count;
    if let Some(mini) = app.get_webview_window("mini") {
        let width = (shown * 90) as f64;
        let _ = mini.set_size(tauri::LogicalSize::new(width, 44.0));
        // The window grows to the right; pull it back if that pushed it off screen.
        if let (Ok(pos), Ok(Some(monitor))) = (mini.outer_position(), mini.current_monitor()) {
            let scale = monitor.scale_factor();
            let outer_width = (width * scale) as i32 + (16.0 * scale) as i32;
            let right_edge = monitor.position().x + monitor.size().width as i32;
            if pos.x + outer_width > right_edge {
                let x = (right_edge - outer_width).max(monitor.position().x);
                let _ = mini.set_position(PhysicalPosition::new(x, pos.y));
            }
        }
    }
}

/// The popup reports the height its content needs, so it always fits exactly
/// however many limits are shown.
#[tauri::command]
fn fit_popup(app: AppHandle, height: f64) {
    if !height.is_finite() {
        return;
    }
    let state = app.state::<AppState>();
    // Once the user has chosen a size, keep it; the content scrolls instead.
    if state.popup_user_size.lock().unwrap().is_some() {
        return;
    }
    if let Some(popup) = app.get_webview_window("popup") {
        let size = (POPUP_WIDTH, height.clamp(160.0, 720.0));
        *state.popup_auto_size.lock().unwrap() = Some(size);
        state.popup_auto_at.store(now_ms(), Ordering::Relaxed);
        let _ = popup.set_size(tauri::LogicalSize::new(size.0, size.1));
    }
}

/// Go back to sizing the popup to its content.
fn reset_popup_size(app: &AppHandle) {
    let state = app.state::<AppState>();
    *state.popup_user_size.lock().unwrap() = None;
    *state.popup_size_pending.lock().unwrap() = None;
    let _ = Settings::update(|s| s.popup_size = None);
    let _ = app.emit("refit", ());
}

fn apply(app: &AppHandle, snap: &Snapshot) {
    let (text, level, tooltip) = tray_view(snap);
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if cfg!(target_os = "macos") {
            // Menu bar convention: a monochrome icon with the figure as text beside it.
            let _ = tray.set_icon_templated(Some(Image::new_owned(icon::render_template(), icon::SIZE, icon::SIZE)));
            let title = if text == "--" { text.clone() } else { format!("{text}%") };
            let _ = tray.set_title(Some(title));
        } else {
            let _ = tray.set_icon(Some(Image::new_owned(icon::render(&text, level), icon::SIZE, icon::SIZE)));
        }
        let _ = tray.set_tooltip(Some(tooltip));
    }
    resize_windows(app, snap.limits.len());
    let _ = app.emit("usage-updated", snap);
}

/// Place the popup next to the tray click, on whichever side has room.
fn position_popup(window: &WebviewWindow, click: PhysicalPosition<f64>) {
    let Ok(size) = window.outer_size() else { return };
    let (w, h) = (size.width as f64, size.height as f64);
    let monitor = window
        .monitor_from_point(click.x, click.y)
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let (mx, my) = (monitor.position().x as f64, monitor.position().y as f64);
    let (mw, mh) = (monitor.size().width as f64, monitor.size().height as f64);

    let margin = 12.0;
    let x = (click.x - w / 2.0).clamp(mx + margin, (mx + mw - w - margin).max(mx + margin));
    // Tray at the bottom (Windows, most Linux): open above. At the top (macOS): open below.
    let y = if click.y > my + mh / 2.0 { click.y - h - margin } else { click.y + margin };
    let y = y.clamp(my + margin, (my + mh - h - margin).max(my + margin));
    let _ = window.set_position(PhysicalPosition::new(x as i32, y as i32));
}

fn show_popup(app: &AppHandle, click: Option<PhysicalPosition<f64>>) {
    let Some(window) = app.get_webview_window("popup") else { return };
    if let Some(click) = click {
        position_popup(&window, click);
    }
    let _ = window.show();
    let _ = window.set_focus();
}

fn toggle_popup(app: &AppHandle, click: PhysicalPosition<f64>) {
    let Some(window) = app.get_webview_window("popup") else { return };
    if window.is_visible().unwrap_or(false) {
        app.state::<AppState>().popup_pinned.store(false, Ordering::Relaxed);
        let _ = window.hide();
        return;
    }
    // Clicking the tray while the popup is open first blurs (and hides) it;
    // without this check the same click would immediately reopen it.
    let hidden_at = app.state::<AppState>().popup_hidden_at.load(Ordering::Relaxed);
    if now_ms() - hidden_at < 300 {
        return;
    }
    show_popup(app, Some(click));
}

fn place_mini(window: &WebviewWindow, settings: &Settings) {
    if let Some((x, y)) = settings.mini_pos {
        // Only reuse a saved position that is still on a connected monitor.
        if window.monitor_from_point(x as f64 + 20.0, y as f64 + 10.0).ok().flatten().is_some() {
            let _ = window.set_position(PhysicalPosition::new(x, y));
            return;
        }
    }
    dock_mini_to_corner(window);
}

/// Put the mini window in the bottom-right corner of the usable screen area,
/// just clear of the taskbar or dock.
fn dock_mini_to_corner(window: &WebviewWindow) {
    let (Ok(Some(monitor)), Ok(size)) = (window.primary_monitor(), window.outer_size()) else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let gap = (10.0 * scale) as i32;
    let x = area.position.x + area.size.width as i32 - size.width as i32 - gap;
    let y = area.position.y + area.size.height as i32 - size.height as i32 - gap;
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

fn set_mini_visible(app: &AppHandle, visible: bool) {
    let settings = Settings::update(|s| s.mini_visible = visible).unwrap_or_else(|_| Settings::load());
    if let Some(window) = app.get_webview_window("mini") {
        if visible {
            place_mini(&window, &settings);
            let _ = window.show();
        } else {
            let _ = window.hide();
        }
    }
    // Keep the tray menu's tick in step when the change came from Settings.
    if let Some(item) = app.state::<AppState>().mini_item.lock().unwrap().as_ref() {
        let _ = item.set_checked(visible);
    }
}

/// Everything the Settings view shows. Start-on-login and the Claude Code
/// prompt hook live in the system and in Claude's settings, not in ours.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct SettingsView {
    warn: f64,
    crit: f64,
    notify_thresholds: bool,
    notify_pace: bool,
    notify_reset: bool,
    notify_context: bool,
    session_details: bool,
    icon_limit: String,
    status_line: String,
    mini_visible: bool,
    autostart: bool,
    prompt_hook: bool,
    chatgpt: bool,
    /// What was found in Codex's logs; shown only, never saved.
    #[serde(default)]
    chatgpt_status: String,
    show_cpu: bool,
    show_gpu: bool,
    /// Whether this computer can report GPU use; never saved.
    #[serde(default)]
    gpu_available: bool,
    show_memory: bool,
    show_network: bool,
}

fn settings_view(app: &AppHandle) -> SettingsView {
    let s = Settings::load();
    SettingsView {
        warn: s.thresholds.warn,
        crit: s.thresholds.crit,
        notify_thresholds: s.notify_thresholds,
        notify_pace: s.notify_pace,
        notify_reset: s.notify_reset,
        notify_context: s.notify_context,
        session_details: s.session_details,
        icon_limit: s.icon_limit,
        status_line: s.status_line.unwrap_or_default(),
        mini_visible: s.mini_visible,
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        prompt_hook: hook::prompt_hook_installed(),
        chatgpt_status: if s.chatgpt { crate::chatgpt::status(usage::now()) } else { String::new() },
        chatgpt: s.chatgpt,
        show_cpu: s.show_cpu,
        show_gpu: s.show_gpu,
        gpu_available: crate::gpu::available(),
        show_memory: s.show_memory,
        show_network: s.show_network,
    }
}

#[tauri::command]
fn get_settings(app: AppHandle) -> SettingsView {
    settings_view(&app)
}

/// Save the Settings view. Returns the settings as they now are, or a message
/// for the first thing that could not be applied.
#[tauri::command]
fn save_settings(app: AppHandle, view: SettingsView) -> Result<SettingsView, String> {
    let before = settings_view(&app);
    let s = Settings::update(|s| {
        let crit = if view.crit.is_finite() { view.crit.clamp(2.0, 100.0) } else { s.thresholds.crit };
        let warn = if view.warn.is_finite() { view.warn.clamp(1.0, crit - 1.0) } else { s.thresholds.warn };
        s.thresholds = usage::Thresholds { warn, crit };
        s.notify_thresholds = view.notify_thresholds;
        s.notify_pace = view.notify_pace;
        s.notify_reset = view.notify_reset;
        s.notify_context = view.notify_context;
        s.session_details = view.session_details;
        s.chatgpt = view.chatgpt;
        s.show_cpu = view.show_cpu;
        s.show_gpu = view.show_gpu;
        s.show_memory = view.show_memory;
        s.show_network = view.show_network;
        s.icon_limit = if view.icon_limit == "highest" { "highest".into() } else { "five_hour".into() };
        let template: String = view.status_line.chars().filter(|c| !c.is_control()).take(120).collect();
        s.status_line = Some(template.trim().to_string()).filter(|t| !t.is_empty());
    })
    .map_err(|e| format!("Could not save settings: {e}"))?;
    let _ = app.emit("system-updated", system_readings(&app, &s));

    // Turning session details off also removes what was recorded.
    if before.session_details && !view.session_details {
        if let Some(path) = usage::sessions_file() {
            let _ = std::fs::remove_file(&path);
        }
    }
    if view.mini_visible != before.mini_visible {
        set_mini_visible(&app, view.mini_visible);
    }
    if view.autostart != before.autostart {
        let launcher = app.autolaunch();
        let result = if view.autostart { launcher.enable() } else { launcher.disable() };
        result.map_err(|e| format!("Could not change start on login: {e}"))?;
    }
    if view.prompt_hook != before.prompt_hook {
        hook::set_prompt_hook(view.prompt_hook)?;
    }

    apply(&app, &current_snapshot(&app));
    Ok(settings_view(&app))
}

#[tauri::command]
fn dock_mini(app: AppHandle) {
    if let Some(window) = app.get_webview_window("mini") {
        dock_mini_to_corner(&window);
    }
}

/// Data for the Week view: a week of 5-hour readings and the 7-day limits.
#[derive(Serialize)]
struct WeekView {
    points: Vec<(i64, f64)>,
    weekly: Option<Limit>,
    chatgpt_weekly: Option<Limit>,
    now: i64,
}

#[tauri::command]
fn get_week(app: AppHandle) -> WeekView {
    let now = usage::now();
    let snap = current_snapshot(&app);
    let find = |key: &str| snap.limits.iter().find(|l| l.key == key).cloned();
    WeekView {
        points: history::since("five_hour", now - 7 * 86400),
        weekly: find("seven_day"),
        chatgpt_weekly: find("chatgpt_seven_day"),
        now,
    }
}

/// Data for the Sessions view.
#[derive(Serialize)]
struct SessionsView {
    enabled: bool,
    sessions: Vec<sessions::Session>,
    breakdown: sessions::Breakdown,
    now: i64,
}

#[tauri::command]
fn get_sessions() -> SessionsView {
    let now = usage::now();
    let enabled = Settings::load().session_details;
    let store = if enabled { sessions::load() } else { sessions::Store::default() };
    let mut live: Vec<sessions::Session> =
        store.sessions.values().filter(|s| now - s.updated_at <= 12 * 3600).cloned().collect();
    live.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
    SessionsView { enabled, sessions: live, breakdown: sessions::breakdown(&store, now, 7), now }
}

#[tauri::command]
fn get_usage(app: AppHandle) -> Snapshot {
    current_snapshot(&app)
}

#[tauri::command]
fn get_system(app: AppHandle) -> Vec<system::Reading> {
    system_readings(&app, &Settings::load())
}

#[tauri::command]
fn hide_popup(app: AppHandle) {
    app.state::<AppState>().popup_pinned.store(false, Ordering::Relaxed);
    if let Some(window) = app.get_webview_window("popup") {
        let _ = window.hide();
    }
}

/// Connect Claude Code's status line to this app (the popup's button).
#[tauri::command]
fn setup_hook(app: AppHandle) -> Snapshot {
    let message = match hook::install() {
        Ok(_) => None,
        Err(e) => Some(e),
    };
    *app.state::<AppState>().notice.lock().unwrap() = message;
    app.state::<AppState>().popup_pinned.store(false, Ordering::Relaxed);
    let snap = current_snapshot(&app);
    apply(&app, &snap);
    snap
}

#[tauri::command]
fn open_details(app: AppHandle) {
    let click = app.get_webview_window("mini").and_then(|w| {
        let pos = w.outer_position().ok()?;
        let size = w.outer_size().ok()?;
        Some(PhysicalPosition::new(pos.x as f64 + size.width as f64 / 2.0, pos.y as f64))
    });
    show_popup(&app, click);
}

/// Watch the usage file and keep the tray, popup and mini window current.
fn spawn_poller(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last: Option<(Snapshot, String)> = None;
        let mut last_recorded = (0, 0);
        let mut had_readings = false;
        let mut alert_state = alerts::load_state();
        loop {
            let mut snap = current_snapshot(&app);
            let captured = (snap.updated_at, snap.chatgpt.as_ref().map_or(0, |c| c.updated_at));
            if captured != last_recorded {
                // A new capture arrived: add it to the trend history once.
                history::record(&snap);
                last_recorded = captured;
                snap = current_snapshot(&app);
            }
            let tooltip = tray_view(&snap).2;
            if last.as_ref().map(|(s, t)| s != &snap || t != &tooltip).unwrap_or(true) {
                let (handle, payload) = (app.clone(), snap.clone());
                let _ = app.run_on_main_thread(move || apply(&handle, &payload));
                last = Some((snap.clone(), tooltip));
            }

            let settings = Settings::load();
            // These change constantly, so they travel apart from the limits
            // and do not redraw the tray.
            let readings = system_readings(&app, &settings);
            // Send one empty list after the last is switched off, in case this
            // loop read the settings just before they changed.
            let any = !readings.is_empty();
            if any || had_readings {
                let _ = app.emit("system-updated", readings);
            }
            had_readings = any;
            let live_sessions = if settings.session_details { sessions::load().sessions } else { Default::default() };
            // Desktop notifications for anything newly worth knowing.
            let before = alert_state.clone();
            let notices = alerts::evaluate(&snap, &live_sessions, &settings, &mut alert_state, usage::now());
            if alert_state != before {
                alerts::save_state(&alert_state);
            }
            for notice in notices {
                let _ = app.notification().builder().title(notice.title).body(notice.body).show();
            }

            let size = app.state::<AppState>().popup_size_pending.lock().unwrap().take();
            if let Some(size) = size {
                let _ = Settings::update(|s| s.popup_size = Some(size));
            }
            let pending = app.state::<AppState>().mini_pos_pending.lock().unwrap().take();
            if let Some(pos) = pending {
                let _ = Settings::update(|s| s.mini_pos = Some(pos));
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    });
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let settings = Settings::load();
    let details = MenuItem::with_id(app, "details", "Show details", true, None::<&str>)?;
    let mini = CheckMenuItem::with_id(app, "mini", "Mini window", true, settings.mini_visible, None::<&str>)?;
    let dock = MenuItem::with_id(app, "dock", "Move mini window to corner", true, None::<&str>)?;
    let refit = MenuItem::with_id(app, "refit", "Reset details window size", true, None::<&str>)?;
    let prefs = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let setup = MenuItem::with_id(app, "setup", "Set up Claude Code status line", true, None::<&str>)?;
    let remove = MenuItem::with_id(app, "remove", "Remove status line setup", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    *app.state::<AppState>().mini_item.lock().unwrap() = Some(mini.clone());
    let menu = Menu::with_items(
        app,
        &[
            &details,
            &mini,
            &dock,
            &refit,
            &prefs,
            &PredefinedMenuItem::separator(app)?,
            &setup,
            &remove,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let (text, level, tooltip) = tray_view(&current_snapshot(app));
    let mini_item = mini.clone();
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::new_owned(icon::render(&text, level), icon::SIZE, icon::SIZE))
        .tooltip(tooltip)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "details" => show_popup(app, None),
            "mini" => {
                let visible = mini_item.is_checked().unwrap_or(true);
                set_mini_visible(app, visible);
            }
            "dock" => {
                if let Some(window) = app.get_webview_window("mini") {
                    dock_mini_to_corner(&window);
                }
            }
            "refit" => {
                reset_popup_size(app);
                show_popup(app, None);
            }
            "settings" => {
                show_popup(app, None);
                let _ = app.emit("open-settings", ());
            }
            "setup" | "remove" => {
                let result = if event.id.as_ref() == "setup" {
                    hook::install()
                } else {
                    // Leave nothing of ours behind in Claude's settings.
                    let _ = hook::set_prompt_hook(false);
                    hook::uninstall()
                };
                // Success is shown by the popup's own state; only errors need a notice.
                *app.state::<AppState>().notice.lock().unwrap() = result.err();
                apply(app, &current_snapshot(app));
                show_popup(app, None);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = event
            {
                toggle_popup(tray.app_handle(), position);
            }
        })
        .build(app)?;
    Ok(())
}

/// Hold an exclusive lock for the life of the process so a second launch exits
/// instead of adding a second tray icon.
fn single_instance_lock() -> Option<std::fs::File> {
    let dir = usage::data_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("app.lock"))
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

pub fn run() {
    let Some(_lock) = single_instance_lock() else {
        return; // already running
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            get_usage,
            get_system,
            hide_popup,
            open_details,
            setup_hook,
            fit_popup,
            get_settings,
            save_settings,
            dock_mini,
            get_week,
            get_sessions
        ])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let handle = app.handle().clone();
            build_tray(&handle)?;

            let settings = Settings::load();
            if let (Some((w, h)), Some(popup)) = (settings.popup_size, handle.get_webview_window("popup")) {
                if w.is_finite() && h.is_finite() {
                    let size = (w.clamp(280.0, 1600.0), h.clamp(160.0, 1600.0));
                    *handle.state::<AppState>().popup_user_size.lock().unwrap() = Some(size);
                    let _ = popup.set_size(tauri::LogicalSize::new(size.0, size.1));
                }
            }
            if settings.mini_visible {
                if let Some(window) = handle.get_webview_window("mini") {
                    place_mini(&window, &settings);
                    let _ = window.show();
                }
            }
            // Not connected yet: open the popup so the connect button is seen.
            if !hook::is_installed() {
                if let Some(window) = handle.get_webview_window("popup") {
                    handle.state::<AppState>().popup_pinned.store(true, Ordering::Relaxed);
                    let _ = window.center();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            spawn_poller(handle);
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::Focused(false) if window.label() == "popup" => {
                if window.state::<AppState>().popup_pinned.load(Ordering::Relaxed) {
                    return;
                }
                window.state::<AppState>().popup_hidden_at.store(now_ms(), Ordering::Relaxed);
                let _ = window.hide();
            }
            WindowEvent::Resized(physical) if window.label() == "popup" => {
                let state = window.state::<AppState>();
                let scale = window.scale_factor().unwrap_or(1.0);
                let (w, h) = (physical.width as f64 / scale, physical.height as f64 / scale);
                if w < 1.0 || h < 1.0 {
                    return; // minimised or not laid out yet
                }
                // Sizes the app chose itself: the configured starting size, the
                // last content fit, or the user's saved size being restored.
                let near = |(ew, eh): (f64, f64)| (w - ew).abs() <= 3.0 && (h - eh).abs() <= 3.0;
                let auto = state.popup_auto_size.lock().unwrap().unwrap_or((POPUP_WIDTH, 300.0));
                let user = *state.popup_user_size.lock().unwrap();
                if near(auto) && user.is_none() || user.is_some_and(near) {
                    return;
                }
                // Resize events from the app's own recent fits can arrive late
                // and out of order; they are not the user.
                if now_ms() - state.popup_auto_at.load(Ordering::Relaxed) < 500 {
                    return;
                }
                // Anything else is the user dragging a border.
                *state.popup_user_size.lock().unwrap() = Some((w, h));
                *state.popup_size_pending.lock().unwrap() = Some((w, h));
            }
            WindowEvent::Moved(pos) if window.label() == "mini" => {
                *window.state::<AppState>().mini_pos_pending.lock().unwrap() = Some((pos.x, pos.y));
            }
            WindowEvent::CloseRequested { api, .. } => {
                // Windows are only hidden; the app quits from the tray menu.
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .run(tauri::generate_context!())
        .expect("failed to start Claude Usage Meter");
}
