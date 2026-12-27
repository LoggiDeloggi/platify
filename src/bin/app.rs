//! Casca Tauri: comandos finos sobre `platify::view` (contrato em dev/API.md) e eventos de sync.
//! `async` tira do thread da janela tudo que toca disco ou rede.
#![cfg_attr(not(test), windows_subsystem = "windows")]

use platify::{data_dir, prefs::View, view};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, http};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

type Res<T> = Result<T, view::Error>;

#[tauri::command(async)]
fn library_get() -> Res<view::Library> {
    view::library_get()
}

#[tauri::command(async)]
fn game_get(key: view::Key) -> Res<view::GameDetail> {
    view::game_get(&key)
}

#[tauri::command(async)]
fn game_prefs_set(key: view::Key, prefs: Value) -> Res<view::GameRow> {
    view::game_prefs_set(&key, &prefs)
}

#[tauri::command(async)]
fn achievement_prefs_set(key: view::Key, achievement: String, prefs: Value) -> Res<view::Achievement> {
    view::achievement_prefs_set(&key, &achievement, &prefs)
}

#[tauri::command(async)]
fn steam_list_attach(key: view::Key) -> Res<()> {
    view::steam_list_attach(&key)
}

#[tauri::command(async)]
fn view_set(app: tauri::AppHandle, view: Value) -> Res<View> {
    let Some(new) = view.get("hotkey").and_then(Value::as_str) else {
        return view::view_set(&view);
    };
    let (old, shortcuts) = (view::hotkey(), app.global_shortcut());
    if new == old {
        return view::view_set(&view);
    }
    // registra o novo antes de soltar o antigo: se estiver ocupado, nada muda
    shortcuts.register(new).map_err(|_| {
        view::Error::new(view::Code::Invalid, format!("o atalho {new} já está em uso por outro programa"))
    })?;
    let saved = view::view_set(&view);
    let _ = shortcuts.unregister(if saved.is_ok() { old.as_str() } else { new });
    saved
}

#[tauri::command(async)]
fn sync_start(app: tauri::AppHandle, store: Option<String>) -> Res<()> {
    view::sync_start(store.as_deref(), false, emitter(app))
}

fn emitter(app: tauri::AppHandle) -> impl Fn(view::Event) + Send + 'static {
    move |e| {
        let _ = app.emit(e.name(), &e);
    }
}

/// Sync automático: um minuto depois de abrir e a cada intervalo, enquanto o app estiver aberto.
fn auto_sync(app: tauri::AppHandle) {
    let mut last: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_secs(60));
        let minutes = u64::from(view::auto_minutes());
        let due = last.is_none_or(|t| t.elapsed() >= Duration::from_secs(minutes * 60));
        // ocupado com outro sync ou login: tenta no próximo minuto
        if minutes > 0 && due && view::sync_start(None, true, emitter(app.clone())).is_ok() {
            last = Some(Instant::now());
        }
    }
}

#[tauri::command]
fn sync_status() -> view::SyncStatus {
    view::sync_status()
}

#[tauri::command(async)]
fn login_submit(store: String, text: String) -> Res<view::Account> {
    view::login_submit(&store, &text)
}

#[tauri::command(async)]
fn open_target(target: Value) -> Res<()> {
    match view::open_target(target)? {
        view::Opened::Url(url) => tauri_plugin_opener::open_url(url, None::<&str>),
        // .env não costuma ter programa associado no Windows
        view::Opened::File(path) => tauri_plugin_opener::open_path(path, cfg!(windows).then_some("notepad.exe")),
    }
    .map_err(|e| view::Error::new(view::Code::NotFound, format!("não consegui abrir: {e}")))
}

#[tauri::command(async)]
fn tips_get(key: view::Key) -> Res<Vec<platify::tips::Tip>> {
    view::tips_get(&key)
}

#[tauri::command(async)]
fn cover_fetch(key: view::Key) -> Res<bool> {
    view::cover_fetch(&key)
}

const OVERLAY: &str = "overlay";

/// Jogo que a Steam diz estar aberto agora. GOG e Epic não informam.
#[tauri::command(async)]
fn running_game() -> Option<view::Key> {
    let mut query = std::process::Command::new("reg");
    query.args(["query", r"HKCU\Software\Valve\Steam", "/v", "RunningAppID"]);
    // sem isto, uma janela de console pisca por cima do jogo
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut query, 0x0800_0000);
    let id = running_appid(&String::from_utf8_lossy(&query.output().ok()?.stdout))?;
    serde_json::from_value(serde_json::json!({ "store": "steam", "id": id })).ok()
}

/// Lê o `0x26c` da saída do `reg query`; 0 = nenhum jogo aberto.
fn running_appid(output: &str) -> Option<String> {
    let hex = output.split_whitespace().find_map(|w| w.strip_prefix("0x"))?;
    u32::from_str_radix(hex, 16).ok().filter(|&id| id > 0).map(|id| id.to_string())
}

#[tauri::command]
fn overlay_hide(app: tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.hide();
    }
}

fn toggle_overlay(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(OVERLAY) else { return };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        return;
    }
    // canto superior direito do monitor onde a janela está
    if let (Ok(Some(monitor)), Ok(size)) = (window.current_monitor(), window.outer_size()) {
        let x = monitor.position().x + monitor.size().width as i32 - size.width as i32 - 24;
        let _ = window.set_position(tauri::PhysicalPosition::new(x, monitor.position().y + 24));
    }
    let _ = window.show();
    let _ = window.set_focus();
    let _ = app.emit_to(OVERLAY, "overlay:show", ());
    refresh_running(app.clone());
}

/// Ao abrir, busca o que mudou na Steam para o jogo aberto, no máximo a cada 2 minutos.
fn refresh_running(app: tauri::AppHandle) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    std::thread::spawn(move || {
        if running_game().is_none() {
            return;
        }
        let Ok(mut last) = LAST.lock() else { return };
        let due = last.is_none_or(|t| t.elapsed() >= Duration::from_secs(120));
        if due && view::sync_start(Some("steam"), true, emitter(app)).is_ok() {
            *last = Some(Instant::now());
        }
    });
}

/// `/<store>-<id>.jpg`: só letras, dígitos, `-` e `_`, então não há como sair de `covers/`.
fn cover_file(path: &str) -> Option<&str> {
    let name = path.strip_prefix('/')?;
    let stem = name.strip_suffix(".jpg")?;
    (!stem.is_empty() && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(name)
}

fn cover(path: &str) -> http::Response<Vec<u8>> {
    match cover_file(path).and_then(|name| std::fs::read(data_dir().join("covers").join(name)).ok()) {
        Some(bytes) => http::Response::builder()
            .header("Content-Type", platify::cover::mime(&bytes).unwrap_or("image/jpeg"))
            .body(bytes),
        None => http::Response::builder().status(404).body(Vec::new()),
    }
    .expect("resposta com cabeçalhos fixos")
}

fn main() {
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_overlay(app);
                    }
                })
                .build(),
        )
        .on_window_event(|window, event| {
            // a sobreposição escondida não pode manter o app vivo
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .setup(|app| {
            let handle = app.handle().clone();
            std::thread::spawn(move || auto_sync(handle));
            // criada escondida já na abertura: criar janela dentro do atalho trava no Windows
            WebviewWindowBuilder::new(app, OVERLAY, WebviewUrl::App("overlay.html".into()))
                .title("Platify overlay")
                .inner_size(440.0, 640.0)
                .decorations(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .build()?;
            let hotkey = view::hotkey();
            if let Err(e) = app.global_shortcut().register(hotkey.as_str()) {
                eprintln!("atalho {hotkey} indisponível: {e}");
            }
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("cover", |_app, request, responder| {
            let path = request.uri().path().to_owned();
            tauri::async_runtime::spawn_blocking(move || responder.respond(cover(&path)));
        })
        .invoke_handler(tauri::generate_handler![
            library_get,
            game_get,
            game_prefs_set,
            achievement_prefs_set,
            steam_list_attach,
            view_set,
            sync_start,
            sync_status,
            login_submit,
            open_target,
            cover_fetch,
            tips_get,
            running_game,
            overlay_hide,
        ])
        .run(tauri::generate_context!())
        .expect("não consegui abrir a janela");
}

#[cfg(test)]
mod tests {
    use super::{cover_file, running_appid};

    #[test]
    fn capa_nao_sai_da_pasta() {
        assert_eq!(cover_file("/steam-620.jpg"), Some("steam-620.jpg"));
        assert_eq!(cover_file("/epic-ab_c.jpg"), Some("epic-ab_c.jpg"));
        for bad in
            ["/../.env", "/..jpg", "/%2e%2e.jpg", "/a/b.jpg", "/a\\b.jpg", "/c:x.jpg", "/.jpg", "/a.png", "a.jpg"]
        {
            assert_eq!(cover_file(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_the_running_steam_app() {
        assert_eq!(running_appid("  RunningAppID    REG_DWORD    0x26c\r\n").as_deref(), Some("620"));
        assert_eq!(running_appid("  RunningAppID    REG_DWORD    0x0").as_deref(), None);
        assert_eq!(running_appid("ERRO").as_deref(), None);
    }
}
