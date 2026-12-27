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
use tauri::webview::{NewWindowResponse, PageLoadEvent, PermissionKind, PermissionResponse};
use tauri::{AppHandle, Manager, State, Url, Webview, WebviewUrl, WebviewWindowBuilder};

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

#[derive(Default, Serialize, serde::Deserialize)]
struct Config {
    #[serde(default)]
    address: String,
    /// Linux only: the person's answer the first time Pi Roam's page asked for
    /// the microphone. macOS keeps that answer itself, in System Settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    microphone: Option<bool>,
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

fn load_config(app: &AppHandle) -> Config {
    config_path(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Config>(&text).ok())
        .unwrap_or_default()
}

fn save_config(app: &AppHandle, config: &Config) -> Result<(), String> {
    let path = config_path(app).ok_or("There is no folder to keep the settings in.")?;
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(path.parent().expect("a file has a folder"))
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|e| format!("The settings could not be saved: {e}."))
}

fn saved_address(app: &AppHandle) -> Url {
    parse_address(&load_config(app).address)
        .unwrap_or_else(|_| parse_address(DEFAULT_ADDRESS).expect("the default address parses"))
}

fn save_address(app: &AppHandle, address: &Url) -> Result<(), String> {
    let mut config = load_config(app);
    if config.address != address.as_str() {
        // An answer about the microphone was for the old address's server.
        config.microphone = None;
    }
    config.address = address.to_string();
    save_config(app, &config)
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

/// The webview asks this before a page gets the microphone or another device.
/// Only Pi Roam's own page may have the microphone, never the status screen.
fn permission_requested(app: &AppHandle, webview: &Webview, kind: PermissionKind) -> PermissionResponse {
    if kind != PermissionKind::Microphone {
        return PermissionResponse::Default;
    }
    let shared = app.state::<Shared>();
    let (showing_page, address) = {
        let inner = shared.inner.lock().unwrap();
        (inner.showing_page, inner.address.clone())
    };
    if !showing_page {
        log(app, "microphone refused: Pi Roam's page is not showing");
        return PermissionResponse::Deny;
    }
    microphone_answer(app, webview, &address)
}

/// macOS asks the person itself the first time, remembers the answer for this
/// app, and lets them change it in System Settings → Privacy & Security →
/// Microphone. Asking here as well would ask twice.
#[cfg(target_os = "macos")]
fn microphone_answer(_app: &AppHandle, _webview: &Webview, _address: &Url) -> PermissionResponse {
    PermissionResponse::Allow
}

/// Linux has no such question of its own, so the app asks once and keeps the
/// answer in its settings until the address changes or the person asks to be
/// asked again.
#[cfg(not(target_os = "macos"))]
fn microphone_answer(app: &AppHandle, _webview: &Webview, address: &Url) -> PermissionResponse {
    let allowed = match load_config(app).microphone {
        Some(saved) => saved,
        None => {
            let allowed = ask_about_microphone(address);
            let mut config = load_config(app);
            config.microphone = Some(allowed);
            if let Err(error) = save_config(app, &config) {
                log(app, &error);
            }
            log(app, &format!("microphone {} for {address}", if allowed { "allowed" } else { "refused" }));
            allowed
        }
    };
    if allowed { PermissionResponse::Allow } else { PermissionResponse::Deny }
}

#[cfg(target_os = "linux")]
thread_local! {
    /// The main window, for the microphone question to sit on. GTK objects stay
    /// on the main thread, where the webview asks.
    static GTK_WINDOW: std::cell::RefCell<Option<gtk::ApplicationWindow>> = const { std::cell::RefCell::new(None) };
}

/// Asks in a dialog on the window and waits for the answer. The webview holds
/// the page's request until then.
#[cfg(target_os = "linux")]
fn ask_about_microphone(address: &Url) -> bool {
    use gtk::prelude::*;
    let parent = GTK_WINDOW.with(|window| window.borrow().clone());
    let dialog = gtk::MessageDialog::new(
        parent.as_ref(),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        gtk::MessageType::Question,
        gtk::ButtonsType::None,
        "Let Pi Roam use the microphone?",
    );
    let host = address.host_str().unwrap_or("Pi Roam");
    dialog.set_secondary_text(Some(&format!(
        "Pi Roam at {host} asks to hear you. Your answer is kept; to change it, choose Ask Again About the Microphone in the Pi Roam menu."
    )));
    dialog.add_button("Don't Allow", gtk::ResponseType::Reject);
    dialog.add_button("Allow", gtk::ResponseType::Accept);
    dialog.set_default_response(gtk::ResponseType::Accept);
    let answer = dialog.run();
    dialog.close();
    answer == gtk::ResponseType::Accept
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn ask_about_microphone(_address: &Url) -> bool {
    false
}

/// Forgets the saved microphone answer, so that Pi Roam's page asks again.
#[cfg(not(target_os = "macos"))]
fn forget_microphone(app: &AppHandle) {
    let mut config = load_config(app);
    config.microphone = None;
    match save_config(app, &config) {
        Ok(()) => log(app, "microphone answer forgotten"),
        Err(error) => log(app, &error),
    }
    let showing = app.state::<Shared>().inner.lock().unwrap().showing_page;
    if let Some(window) = app.get_webview_window("main").filter(|_| showing) {
        // A page that was refused keeps that answer until it loads again.
        let _ = window.eval("location.reload()");
    }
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
        let microphone = MenuItem::with_id(app, "microphone", "Ask Again About the Microphone", true, None::<&str>)?;
        let own = Submenu::with_items(app, "Pi Roam", true, &[&about, &address, &reload, &microphone, &line, &quit])?;
        Menu::with_items(app, &[&own])
    }
}

fn menu_clicked(app: &AppHandle, id: &str) {
    let shared = app.state::<Shared>();
    let view = match id {
        "about" => "about",
        "address" => "address",
        "quit" => return app.exit(0),
        #[cfg(not(target_os = "macos"))]
        "microphone" => return forget_microphone(app),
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

            let (navigating, opening, loading, asking) = (handle.clone(), handle.clone(), handle.clone(), handle.clone());
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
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
                .on_permission_request(move |webview, kind| permission_requested(&asking, &webview, kind))
                .build()?;

            #[cfg(target_os = "linux")]
            {
                GTK_WINDOW.with(|slot| *slot.borrow_mut() = window.gtk_window().ok());
                // WebKitGTK leaves the microphone API off unless it is asked for.
                window.with_webview(|webview| {
                    use webkit2gtk::{SettingsExt, WebViewExt};
                    if let Some(settings) = webview.inner().settings() {
                        settings.set_enable_media_stream(true);
                    }
                })?;
            }
            #[cfg(not(target_os = "linux"))]
            let _ = window;

            std::thread::spawn(move || watch(handle, woken));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to run the Pi Roam app");
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn a_config_from_before_the_microphone_still_reads() {
        let config: Config = serde_json::from_str(r#"{ "address": "https://pi.example:8799/" }"#).unwrap();
        assert_eq!(config.address, "https://pi.example:8799/");
        assert_eq!(config.microphone, None);
    }

    #[test]
    fn the_microphone_answer_is_kept_only_once_given() {
        let unasked = Config { address: "https://pi.example/".into(), microphone: None };
        assert!(!serde_json::to_string(&unasked).unwrap().contains("microphone"));
        let allowed = Config { microphone: Some(true), ..unasked };
        let text = serde_json::to_string(&allowed).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap().microphone, Some(true));
    }
}
