// Ferah: a lightweight system monitor & optimizer for developers.
// SPDX-License-Identifier: MIT

mod battery;
mod categories;
mod cleaner;
mod killer;
mod monitor;
mod ollama;
mod platform;
mod ports;
mod security;
mod settings;
mod util;

#[cfg(test)]
mod fuzz;

use categories::Category;
use monitor::{Monitor, Snapshot};
use serde::Serialize;
use settings::{Settings, UserTheme};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewWindow, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_notification::NotificationExt;

const IDLE_INTERVAL: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(150);
const REPO_URL: &str = "https://github.com/fo59/Ferah";
const SPEEDTEST_URL: &str = "https://speed.cloudflare.com";
const SECURITY_TTL: Duration = Duration::from_secs(60);
const BATTERY_TTL: Duration = Duration::from_secs(20);
const NOTIFY_COOLDOWN: Duration = Duration::from_secs(15 * 60);

struct AppState {
    monitor: Mutex<Monitor>,
    settings: Mutex<Settings>,
    last: Mutex<Option<Snapshot>>,
    config_dir: PathBuf,
    wake: AtomicBool,
    main_visible: AtomicBool,
    /// True when the panel was opened as a normal window (app launch, Dock,
    /// menu, widget) rather than as a popover from the tray icon. A pinned
    /// panel stays on screen when it loses focus.
    main_pinned: AtomicBool,
    widget_visible: AtomicBool,
    last_blur_hide: Mutex<Option<Instant>>,
    clean_items: Mutex<Vec<cleaner::Item>>,
    ui_lang: Mutex<String>,
    security_cache: Mutex<Option<(Instant, Vec<security::Check>)>>,
    battery_cache: Mutex<Option<(Instant, Option<battery::Battery>)>>,
}

/// A poisoned lock only means another thread panicked mid-update; the data
/// is still usable for a monitor, so recover instead of crashing.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- windows

fn show_main(app: &AppHandle, near: Option<PhysicalPosition<f64>>) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let st = app.state::<AppState>();
    st.main_pinned.store(near.is_none(), Ordering::Relaxed);
    if let Some(pos) = near {
        place_near(app, &w, pos);
    }
    let _ = w.show();
    let _ = w.unminimize();
    let _ = w.set_focus();
    st.main_visible.store(true, Ordering::Relaxed);
    st.wake.store(true, Ordering::Relaxed);
}

fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    app.state::<AppState>()
        .main_visible
        .store(false, Ordering::Relaxed);
}

fn toggle_main(app: &AppHandle, near: Option<PhysicalPosition<f64>>) {
    let st = app.state::<AppState>();
    // Clicking the tray icon blurs (and hides) the panel just before the
    // click arrives; don't immediately reopen it.
    let just_hidden =
        lock(&st.last_blur_hide).is_some_and(|t| t.elapsed() < Duration::from_millis(350));
    if st.main_visible.load(Ordering::Relaxed) {
        hide_main(app);
    } else if !just_hidden {
        show_main(app, near);
    }
}

fn place_near(app: &AppHandle, w: &WebviewWindow, pos: PhysicalPosition<f64>) {
    let Ok(size) = w.outer_size() else { return };
    let Ok(Some(mon)) = app.monitor_from_point(pos.x, pos.y) else {
        return;
    };
    let (mx, my) = (mon.position().x as f64, mon.position().y as f64);
    let (mw, mh) = (mon.size().width as f64, mon.size().height as f64);
    let (w_, h_) = (size.width as f64, size.height as f64);
    let margin = 10.0 * mon.scale_factor();
    let x = (pos.x - w_ / 2.0).clamp(mx + margin, mx + mw - w_ - margin);
    let y = if pos.y - my < mh / 2.0 {
        pos.y + margin * 1.4
    } else {
        pos.y - h_ - margin * 1.4
    };
    let _ = w.set_position(PhysicalPosition::new(x, y.clamp(my, my + mh - h_)));
}

fn set_widget(app: &AppHandle, visible: bool) {
    let Some(w) = app.get_webview_window("widget") else {
        return;
    };
    if visible {
        let _ = w.show();
    } else {
        let _ = w.hide();
    }
    let st = app.state::<AppState>();
    st.widget_visible.store(visible, Ordering::Relaxed);
    st.wake.store(true, Ordering::Relaxed);
    let mut s = lock(&st.settings);
    if s.widget != visible {
        s.widget = visible;
        let _ = s.save(&st.config_dir);
    }
    let _ = app.emit("settings", s.clone());
}

// ---------------------------------------------------------------- commands

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Option<Snapshot> {
    state.wake.store(true, Ordering::Relaxed);
    lock(&state.last).clone()
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Settings {
    lock(&state.settings).clone()
}

#[tauri::command]
fn set_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<Settings, String> {
    let s = settings.sanitize();
    s.save(&state.config_dir).map_err(|e| e.to_string())?;
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_always_on_top(s.always_on_top);
    }
    let widget = s.widget;
    *lock(&state.settings) = s.clone();
    if widget != state.widget_visible.load(Ordering::Relaxed) {
        set_widget(&app, widget);
    }
    state.wake.store(true, Ordering::Relaxed);
    let _ = app.emit("settings", s.clone());
    Ok(s)
}

#[tauri::command]
fn kill_targets(state: State<'_, AppState>, targets: Vec<(u32, u64)>) -> killer::KillReport {
    let escalate = lock(&state.settings).escalate;
    let report = killer::terminate(targets, escalate);
    state.wake.store(true, Ordering::Relaxed);
    report
}

#[derive(Serialize, Default, Clone)]
struct RelaxReport {
    groups: usize,
    processes: usize,
    refused: usize,
    models_unloaded: usize,
    freed_estimate: u64,
}

fn do_relax(state: &AppState, categories: Vec<Category>) -> RelaxReport {
    let categories: Vec<Category> = categories
        .into_iter()
        .filter(|c| *c != Category::System)
        .collect();
    let escalate = lock(&state.settings).escalate;
    let groups = {
        let mut m = lock(&state.monitor);
        m.refresh(true);
        m.groups().to_vec()
    };
    let mut report = RelaxReport::default();
    let mut targets = Vec::new();
    for g in groups
        .iter()
        .filter(|g| g.killable && categories.contains(&g.category))
    {
        report.groups += 1;
        if g.ollama {
            if let Some(n) = ollama::unload_all() {
                report.models_unloaded += n;
                report.freed_estimate += g.memory.saturating_sub(200 * 1024 * 1024);
                continue;
            }
        }
        report.freed_estimate += g.memory;
        targets.extend(g.targets.iter().copied());
    }
    let k = killer::terminate(targets, escalate);
    report.processes = k.signalled;
    report.refused = k.refused;
    state.wake.store(true, Ordering::Relaxed);
    report
}

#[tauri::command]
async fn relax(app: AppHandle, categories: Option<Vec<Category>>) -> RelaxReport {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let cats = categories.unwrap_or_else(|| lock(&state.settings).relax.clone());
        do_relax(&state, cats)
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
async fn unload_ollama() -> Option<usize> {
    tauri::async_runtime::spawn_blocking(ollama::unload_all)
        .await
        .ok()
        .flatten()
}

#[tauri::command]
fn toggle_widget(app: AppHandle, state: State<'_, AppState>) {
    let v = !state.widget_visible.load(Ordering::Relaxed);
    set_widget(&app, v);
}

#[tauri::command]
fn hide_self(app: AppHandle, window: WebviewWindow) {
    match window.label() {
        "widget" => set_widget(&app, false),
        _ => hide_main(&app),
    }
}

#[tauri::command]
fn open_main(app: AppHandle) {
    show_main(&app, None);
}

#[tauri::command]
fn user_themes(state: State<'_, AppState>) -> Vec<UserTheme> {
    settings::load_user_themes(&state.config_dir)
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let al = app.autolaunch();
    let r = if enabled { al.enable() } else { al.disable() };
    r.map_err(|e| e.to_string())?;
    Ok(al.is_enabled().unwrap_or(false))
}

/// Opens one of a fixed set of targets; never an arbitrary path or URL.
#[tauri::command]
fn open_target(state: State<'_, AppState>, target: String) -> Result<(), String> {
    let arg = match target.as_str() {
        "themes" => {
            let dir = settings::themes_dir(&state.config_dir);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            dir.into_os_string()
        }
        "repo" => REPO_URL.into(),
        // Opens the speed test in the user's browser; Ferah itself never connects.
        "speedtest" => SPEEDTEST_URL.into(),
        _ => return Err("unknown target".into()),
    };
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    std::process::Command::new(opener)
        .arg(arg)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn app_info() -> serde_json::Value {
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "repo": REPO_URL,
    })
}

/// Keeps the native glass material in sync with the theme (light/dark).
#[tauri::command]
fn set_appearance(app: AppHandle, dark: bool) {
    let theme = if dark {
        tauri::Theme::Dark
    } else {
        tauri::Theme::Light
    };
    for label in ["main", "widget"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_theme(Some(theme));
        }
    }
}

// ---------------------------------------------------------------- tools

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static, fallback: T) -> T {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .unwrap_or(fallback)
}

#[tauri::command]
async fn ollama_status() -> ollama::Status {
    blocking(ollama::status, ollama::Status::default()).await
}

#[tauri::command]
async fn ollama_unload(name: String) -> bool {
    blocking(move || ollama::unload(&name), false).await
}

#[tauri::command]
async fn list_ports() -> Vec<ports::PortInfo> {
    blocking(ports::list, Vec::new()).await
}

#[tauri::command]
async fn security_checks(app: AppHandle) -> Vec<security::Check> {
    blocking(
        move || {
            let st = app.state::<AppState>();
            if let Some((t, c)) = lock(&st.security_cache).as_ref() {
                if t.elapsed() < SECURITY_TTL {
                    return c.clone();
                }
            }
            let checks = security::run_checks();
            *lock(&st.security_cache) = Some((Instant::now(), checks.clone()));
            checks
        },
        Vec::new(),
    )
    .await
}

#[tauri::command]
async fn battery_info(app: AppHandle) -> Option<battery::Battery> {
    blocking(
        move || {
            let st = app.state::<AppState>();
            if let Some((t, b)) = lock(&st.battery_cache).as_ref() {
                if t.elapsed() < BATTERY_TTL {
                    return b.clone();
                }
            }
            let b = battery::read();
            *lock(&st.battery_cache) = Some((Instant::now(), b.clone()));
            b
        },
        None,
    )
    .await
}

/// Lowercase names of all running processes (used to refuse cleaning a
/// cache whose tool is running).
fn running_names() -> HashSet<String> {
    let Ok(mut sys) = sysinfo::System::new() else {
        return HashSet::new();
    };
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::nothing(),
    );
    sys.processes()
        .values()
        .map(|p| p.name().to_string_lossy().to_lowercase())
        .collect()
}

#[tauri::command]
async fn clean_scan(app: AppHandle) -> Vec<cleaner::Item> {
    blocking(
        move || {
            let Some(home) = util::home_dir() else {
                return Vec::new();
            };
            let items = cleaner::scan(&home, &cleaner::default_app_dirs(&home), &running_names());
            *lock(&app.state::<AppState>().clean_items) = items.clone();
            items
        },
        Vec::new(),
    )
    .await
}

#[tauri::command]
async fn clean_item(app: AppHandle, id: String) -> cleaner::CleanReport {
    blocking(
        move || {
            let st = app.state::<AppState>();
            let Some(home) = util::home_dir() else {
                return cleaner::CleanReport::default();
            };
            // Only items from the last scan can be cleaned; the UI sends just an id.
            let item = lock(&st.clean_items).iter().find(|i| i.id == id).cloned();
            let Some(item) = item else {
                return cleaner::CleanReport {
                    error: Some("unknown item".into()),
                    ..Default::default()
                };
            };
            let report = cleaner::clean(&home, &item, &running_names());
            if report.error.is_none() {
                lock(&st.clean_items).retain(|i| i.id != id);
            }
            report
        },
        cleaner::CleanReport::default(),
    )
    .await
}

#[tauri::command]
fn set_ui_language(state: State<'_, AppState>, lang: String) {
    if matches!(lang.as_str(), "en" | "tr") {
        *lock(&state.ui_lang) = lang;
    }
}

// ---------------------------------------------------------------- notifications

/// Sends a desktop notification when a problem persists, at most once per
/// cooldown per kind. Runs in the sampler, so it works with the panel closed.
#[derive(Default)]
struct Notifier {
    since: std::collections::HashMap<&'static str, Instant>,
    last_sent: std::collections::HashMap<&'static str, Instant>,
}

impl Notifier {
    fn check(&mut self, app: &AppHandle, snap: &Snapshot) {
        let st = app.state::<AppState>();
        if !lock(&st.settings).notify {
            return;
        }
        let tr = lock(&st.ui_lang).as_str() == "tr";
        let conditions: [(&'static str, bool, Duration); 3] = [
            (
                "throttling",
                matches!(snap.temps.thermal, Some("serious" | "critical")),
                Duration::from_secs(60),
            ),
            (
                "memory",
                snap.memory.pressure == "critical",
                Duration::from_secs(30),
            ),
            (
                "hot",
                snap.temps.cpu.is_some_and(|t| t >= snap.temps.critical_at),
                Duration::from_secs(60),
            ),
        ];
        for (kind, active, after) in conditions {
            if !active {
                self.since.remove(kind);
                continue;
            }
            let since = *self.since.entry(kind).or_insert_with(Instant::now);
            let cooled = self
                .last_sent
                .get(kind)
                .is_none_or(|t| t.elapsed() >= NOTIFY_COOLDOWN);
            if since.elapsed() >= after && cooled {
                let (title, body) = match (kind, tr) {
                    ("throttling", true) => ("Bilgisayarın ısındı", "macOS çipi korumak için hızı düşürüyor. Ağır işleri durdurmayı düşünebilirsin."),
                    ("throttling", false) => ("Your Mac is running hot", "macOS is throttling to protect the chip. Consider stopping heavy work."),
                    ("memory", true) => ("Bellek baskısı kritik", "RAM doldu, sistem diske yazıyor. Ferah'tan ağır bir şeyi kapatabilirsin."),
                    ("memory", false) => ("Memory pressure is critical", "RAM is full and the system is swapping. Free something heavy in Ferah."),
                    (_, true) => ("İşlemci çok sıcak", "Sıcaklık uzun süredir yüksek. Ağır işleri durdurmayı düşünebilirsin."),
                    (_, false) => ("CPU is very hot", "The temperature has been high for a while. Consider stopping heavy work."),
                };
                let _ = app.notification().builder().title(title).body(body).show();
                self.last_sent.insert(kind, Instant::now());
            }
        }
    }
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

// ---------------------------------------------------------------- sampler

fn tray_text(s: &Snapshot, mode: &str) -> Option<String> {
    let gb = s.memory.used as f64 / 1024f64.powi(3);
    match mode {
        "cpu" => Some(format!("{:.0}%", s.cpu.usage)),
        "mem" => Some(format!("{gb:.1}G")),
        "both" => Some(format!("{:.0}% · {gb:.1}G", s.cpu.usage)),
        _ => None,
    }
}

fn start_sampler(app: AppHandle) {
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || {
            let mut last: Option<Instant> = None;
            let mut last_tray: Option<String> = None;
            let mut notifier = Notifier::default();
            loop {
                let st = app.state::<AppState>();
                let main_vis = st.main_visible.load(Ordering::Relaxed);
                let visible = main_vis || st.widget_visible.load(Ordering::Relaxed);
                let (refresh_ms, tray_mode) = {
                    let s = lock(&st.settings);
                    (s.refresh_ms, s.tray.clone())
                };
                let interval = if visible {
                    Duration::from_millis(refresh_ms)
                } else {
                    IDLE_INTERVAL
                };
                let woke = st.wake.swap(false, Ordering::Relaxed);
                if woke || last.is_none_or(|t| t.elapsed() >= interval) {
                    let snap = lock(&st.monitor).refresh(main_vis);
                    last = Some(Instant::now());
                    let text = tray_text(&snap, &tray_mode);
                    if text != last_tray {
                        if let Some(tray) = app.tray_by_id("main") {
                            let _ = tray.set_title(text.as_deref());
                            let _ = tray.set_tooltip(Some(format!(
                                "CPU {:.0}% · RAM {:.1} GB",
                                snap.cpu.usage,
                                snap.memory.used as f64 / 1024f64.powi(3)
                            )));
                        }
                        last_tray = text;
                    }
                    if visible {
                        let _ = app.emit("metrics", &snap);
                    }
                    notifier.check(&app, &snap);
                    *lock(&st.last) = Some(snap);
                }
                std::thread::sleep(TICK);
            }
        })
        .expect("failed to start sampler thread");
}

// ---------------------------------------------------------------- setup

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show panel", true, None::<&str>)?;
    let widget = MenuItem::with_id(app, "widget", "Toggle widget", true, None::<&str>)?;
    let relax = MenuItem::with_id(app, "relax", "Relax system", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &widget, &relax, &sep, &quit])?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;

    TrayIconBuilder::with_id("main")
        .icon_templated(icon)
        .tooltip("Ferah")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "show" => show_main(app, None),
            "widget" => {
                let v = !app
                    .state::<AppState>()
                    .widget_visible
                    .load(Ordering::Relaxed);
                set_widget(app, v);
            }
            // Never act from the menu directly: open the panel with the
            // Relax button armed so the user confirms what will be stopped.
            "relax" => {
                show_main(app, None);
                let _ = app.emit("arm-relax", ());
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = e
            {
                toggle_main(tray.app_handle(), Some(position));
            }
        })
        .build(app)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app, None)
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_denylist(&["main"])
                .with_state_flags(tauri_plugin_window_state::StateFlags::POSITION)
                .build(),
        )
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let config_dir = app.path().app_config_dir()?;
            let settings = Settings::load(&config_dir);
            let widget = settings.widget;
            let on_top = settings.always_on_top;
            app.manage(AppState {
                monitor: Mutex::new(Monitor::new()?),
                settings: Mutex::new(settings),
                last: Mutex::new(None),
                config_dir,
                wake: AtomicBool::new(true),
                main_visible: AtomicBool::new(false),
                main_pinned: AtomicBool::new(false),
                widget_visible: AtomicBool::new(false),
                last_blur_hide: Mutex::new(None),
                clean_items: Mutex::new(Vec::new()),
                ui_lang: Mutex::new("en".into()),
                security_cache: Mutex::new(None),
                battery_cache: Mutex::new(None),
            });

            let handle = app.handle().clone();
            build_tray(&handle)?;
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_always_on_top(on_top);
            }
            if widget {
                set_widget(&handle, true);
            }
            if !std::env::args().any(|a| a == "--hidden") {
                show_main(&handle, None);
            }
            start_sampler(handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            let app = window.app_handle();
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    if window.label() == "main" {
                        hide_main(app);
                    } else {
                        set_widget(app, false);
                    }
                }
                WindowEvent::Focused(false) if window.label() == "main" => {
                    let st = app.state::<AppState>();
                    let (hide, on_top) = {
                        let s = lock(&st.settings);
                        (s.hide_on_blur, s.always_on_top)
                    };
                    let pinned = st.main_pinned.load(Ordering::Relaxed);
                    if hide && !on_top && !pinned && st.main_visible.load(Ordering::Relaxed) {
                        *lock(&st.last_blur_hide) = Some(Instant::now());
                        hide_main(app);
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_settings,
            set_settings,
            kill_targets,
            relax,
            unload_ollama,
            toggle_widget,
            hide_self,
            open_main,
            user_themes,
            get_autostart,
            set_autostart,
            open_target,
            app_info,
            set_appearance,
            ollama_status,
            ollama_unload,
            list_ports,
            security_checks,
            battery_info,
            clean_scan,
            clean_item,
            set_ui_language,
            quit
        ])
        .build(tauri::generate_context!())
        .expect("error while building Ferah")
        .run(|_app, _event| {
            // Opening Ferah again from Finder, Launchpad or Spotlight while it
            // is already running brings the panel back instead of doing nothing.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                show_main(_app, None);
            }
        });
}
