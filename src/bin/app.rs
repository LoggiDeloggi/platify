//! Casca Tauri: comandos finos sobre `platify::view` (contrato em dev/API.md) e eventos de sync.
//! `async` tira do thread da janela tudo que toca disco ou rede.
#![cfg_attr(not(test), windows_subsystem = "windows")]

use platify::{data_dir, prefs::View, view};
use serde_json::Value;
use tauri::{Emitter, http};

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
fn view_set(view: Value) -> Res<View> {
    view::view_set(&view)
}

#[tauri::command(async)]
fn sync_start(app: tauri::AppHandle, store: Option<String>) -> Res<()> {
    view::sync_start(store.as_deref(), move |e| {
        let _ = app.emit(e.name(), &e);
    })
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
fn cover_fetch(key: view::Key) -> Res<bool> {
    view::cover_fetch(&key)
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
        .register_asynchronous_uri_scheme_protocol("cover", |_app, request, responder| {
            let path = request.uri().path().to_owned();
            tauri::async_runtime::spawn_blocking(move || responder.respond(cover(&path)));
        })
        .invoke_handler(tauri::generate_handler![
            library_get,
            game_get,
            game_prefs_set,
            achievement_prefs_set,
            view_set,
            sync_start,
            sync_status,
            login_submit,
            open_target,
            cover_fetch,
        ])
        .run(tauri::generate_context!())
        .expect("não consegui abrir a janela");
}

#[cfg(test)]
mod tests {
    use super::cover_file;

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
}
