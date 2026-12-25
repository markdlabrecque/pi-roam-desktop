// The Pi Roam desktop app: one window that shows Pi Roam's page once the
// address answers, and the app's own status screen while it does not.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod check;

use check::{check, parse_address, Outcome, DEFAULT_ADDRESS};
use serde::Serialize;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, Manager, State, Url, WebviewUrl, WebviewWindowBuilder};

const TIMEOUT: Duration = Duration::from_secs(5);
const WHILE_SHOWN: Duration = Duration::from_secs(30);
const WHILE_FAILING: Duration = Duration::from_secs(10);
/// Where Linux and macOS serve the files in ../ui.
const STATUS_SCREEN: &str = "tauri://localhost/index.html";

struct Inner {
    address: Url,
    /// Counts address changes, so that an answer about an old address is dropped.
    generation: u64,
    outcome: Option<Outcome>,
    showing_page: bool,
    /// Set while the person reads About or types an address.
    view: Option<&'static str>,
    /// Where in Pi Roam's page the person was, to go back there.
    last_page: Option<Url>,
}

struct Shared {
    inner: Mutex<Inner>,
    wake: Sender<()>,
}

#[derive(Serialize, serde::Deserialize)]
struct Config {
    address: String,
}

#[derive(Serialize)]
struct Status {
    address: String,
    version: String,
    outcome: Option<Outcome>,
    view: Option<&'static str>,
}

fn log(app: &AppHandle, line: &str) {
    eprintln!("{line}");
    let Ok(dir) = app.path().app_log_dir() else { return };
    let path = dir.join("pi-roam.log");
    // Start over rather than grow without end.
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = std::fs::remove_file(&path);
    }
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = writeln!(file, "{now} {line}");
    }
}

fn config_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("config.json"))
}

fn saved_address(app: &AppHandle) -> Url {
    config_path(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Config>(&text).ok())
        .and_then(|config| parse_address(&config.address).ok())
        .unwrap_or_else(|| parse_address(DEFAULT_ADDRESS).expect("the default address parses"))
}

fn save_address(app: &AppHandle, address: &Url) -> Result<(), String> {
    let path = config_path(app).ok_or("There is no folder to keep the address in.")?;
    let config = Config { address: address.to_string() };
    let text = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(path.parent().expect("a file has a folder"))
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|e| format!("The address could not be saved: {e}."))
}

/// Shows `url` in the window. Never call this holding the lock: the window asks
/// `may_navigate`, which takes it.
fn navigate(app: &AppHandle, url: Url) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(error) = window.navigate(url) {
            log(app, &format!("could not navigate: {error}"));
        }
    }
}

/// Leaves Pi Roam's page for the status screen, remembering where the person was.
fn show_status_screen(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let here = app.get_webview_window("main").and_then(|w| w.url().ok());
    {
        let mut inner = shared.inner.lock().unwrap();
        if !inner.showing_page {
            return;
        }
        inner.showing_page = false;
        inner.last_page = here.filter(|url| url.origin() == inner.address.origin());
    }
    navigate(app, Url::parse(STATUS_SCREEN).expect("the status screen's address parses"));
}

fn watch(app: AppHandle, woken: Receiver<()>) {
    let shared = app.state::<Shared>();
    loop {
        let (address, generation) = {
            let inner = shared.inner.lock().unwrap();
            (inner.address.clone(), inner.generation)
        };
        let outcome = check(&address, TIMEOUT);
        let (changed, target, lost) = {
            let mut inner = shared.inner.lock().unwrap();
            if generation != inner.generation {
                continue;
            }
            let changed = inner.outcome.as_ref() != Some(&outcome);
            inner.outcome = Some(outcome.clone());
            let ok = outcome == Outcome::Ok;
            let target = (ok && !inner.showing_page && inner.view.is_none()).then(|| {
                inner.showing_page = true;
                inner.last_page.clone().unwrap_or_else(|| address.clone())
            });
            (changed, target, !ok && inner.showing_page)
        };
        if changed {
            log(&app, &format!("check {address}: {outcome:?}"));
        }
        if let Some(target) = target {
            navigate(&app, target);
        }
        if lost {
            show_status_screen(&app);
        }
        let wait = if outcome == Outcome::Ok { WHILE_SHOWN } else { WHILE_FAILING };
        if woken.recv_timeout(wait) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
}

fn open_outside(app: &AppHandle, url: &Url) {
    if matches!(url.scheme(), "http" | "https" | "mailto") {
        log(app, &format!("opening in the browser: {url}"));
        if let Err(error) = open::that_detached(url.as_str()) {
            log(app, &format!("could not open the browser: {error}"));
        }
    }
}

/// The window holds the status screen and Pi Roam's own page. Anything else
/// goes to the default browser.
fn may_navigate(app: &AppHandle, url: &Url) -> bool {
    let address = app.state::<Shared>().inner.lock().unwrap().address.clone();
    if url.scheme() == "tauri" || url.as_str() == "about:blank" || url.origin() == address.origin() {
        return true;
    }
    open_outside(app, url);
    false
}

#[tauri::command]
fn status(app: AppHandle, shared: State<Shared>) -> Status {
    let inner = shared.inner.lock().unwrap();
    Status {
        address: inner.address.to_string(),
        version: app.package_info().version.to_string(),
        outcome: inner.outcome.clone(),
        view: inner.view,
    }
}

#[tauri::command]
fn retry(shared: State<Shared>) {
    shared.inner.lock().unwrap().outcome = None;
    let _ = shared.wake.send(());
}

#[tauri::command]
fn set_address(app: AppHandle, shared: State<Shared>, address: String) -> Result<(), String> {
    let address = parse_address(&address)?;
    save_address(&app, &address)?;
    log(&app, &format!("address changed to {address}"));
    {
        let mut inner = shared.inner.lock().unwrap();
        inner.address = address;
        inner.generation += 1;
        inner.outcome = None;
        inner.view = None;
        inner.last_page = None;
    }
    let _ = shared.wake.send(());
    Ok(())
}

/// Keeps the status screen up while an address is typed.
#[tauri::command]
fn hold(shared: State<Shared>) {
    shared.inner.lock().unwrap().view = Some("address");
}

#[tauri::command]
fn back(shared: State<Shared>) {
    shared.inner.lock().unwrap().view = None;
    let _ = shared.wake.send(());
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let about = MenuItem::with_id(app, "about", "About Pi Roam", true, None::<&str>)?;
    let address = MenuItem::with_id(app, "address", "Change address…", true, None::<&str>)?;
    let reload = MenuItem::with_id(app, "reload", "Reload", true, Some("CmdOrCtrl+R"))?;
    let line = PredefinedMenuItem::separator(app)?;
    #[cfg(target_os = "macos")]
    {
        let quit = PredefinedMenuItem::quit(app, None)?;
        let hide = PredefinedMenuItem::hide(app, None)?;
        let own = Submenu::with_items(app, "Pi Roam", true, &[&about, &address, &reload, &line, &hide, &quit])?;
        // Without an Edit menu, macOS gives a window no copy or paste keys.
        let edit = Submenu::with_items(app, "Edit", true, &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ])?;
        let window = Submenu::with_items(app, "Window", true, &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ])?;
        Menu::with_items(app, &[&own, &edit, &window])
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Linux has no predefined Quit item.
        let quit = MenuItem::with_id(app, "quit", "Quit", true, Some("CmdOrCtrl+Q"))?;
        let own = Submenu::with_items(app, "Pi Roam", true, &[&about, &address, &reload, &line, &quit])?;
        Menu::with_items(app, &[&own])
    }
}

fn menu_clicked(app: &AppHandle, id: &str) {
    let shared = app.state::<Shared>();
    let view = match id {
        "about" => "about",
        "address" => "address",
        "quit" => return app.exit(0),
        "reload" => {
            let showing = shared.inner.lock().unwrap().showing_page;
            match app.get_webview_window("main") {
                Some(window) if showing => drop(window.eval("location.reload()")),
                _ => drop(shared.wake.send(())),
            }
            return;
        }
        _ => return,
    };
    shared.inner.lock().unwrap().view = Some(view);
    // Reading the window's address waits for the main thread, which runs this.
    let app = app.clone();
    std::thread::spawn(move || show_status_screen(&app));
}

fn main() {
    let builder = tauri::Builder::default();
    // Opening the app brings it forward anyway. This lets `open -g` leave the
    // focus where it is.
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(false);
    builder
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .invoke_handler(tauri::generate_handler![status, retry, set_address, hold, back])
        .menu(menu)
        .on_menu_event(|app, event| menu_clicked(app, event.id().as_ref()))
        .setup(|app| {
            let handle = app.handle().clone();
            let (wake, woken) = channel();
            let inner = Inner {
                address: saved_address(&handle),
                generation: 0,
                outcome: None,
                showing_page: false,
                view: None,
                last_page: None,
            };
            log(&handle, &format!("Pi Roam {} at {}", app.package_info().version, inner.address));
            app.manage(Shared { inner: Mutex::new(inner), wake });

            let (navigating, opening, loading) = (handle.clone(), handle.clone(), handle.clone());
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Pi Roam")
                .inner_size(1200.0, 820.0)
                .min_inner_size(360.0, 480.0)
                .on_navigation(move |url| may_navigate(&navigating, url))
                .on_new_window(move |url, _| {
                    open_outside(&opening, &url);
                    NewWindowResponse::Deny
                })
                .on_page_load(move |_, payload| {
                    if payload.event() == PageLoadEvent::Finished {
                        log(&loading, &format!("loaded {}", payload.url()));
                    }
                })
                .build()?;

            std::thread::spawn(move || watch(handle, woken));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to run the Pi Roam app");
}
