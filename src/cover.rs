//! Capas de "Jogando agora", baixadas para covers/. Só fontes públicas: nunca usa login nem tokens.

use crate::{Res, Store, epic, gog, net};
use std::{fs, path::Path, sync::Mutex};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// As URLs de GOG e Epic vêm de metadados: só estes servidores são aceitos.
const HOSTS: [&str; 4] = ["shared.steamstatic.com", "images.gog.com", "cdn1.epicgames.com", "cdn2.unrealengine.com"];

fn allowed(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| HOSTS.contains(&host))
}

/// O id vai dentro de URLs: só o formato que cada loja usa.
fn valid_id(store: Store, id: &str) -> bool {
    match store {
        Store::Steam => id.parse::<u32>().is_ok(),
        Store::Gog => (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()),
        Store::Epic => (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()),
    }
}

/// Tipo da imagem pelos primeiros bytes; None para o que não for JPEG, PNG ou WebP.
pub fn mime(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn urls(store: Store, id: &str) -> Vec<String> {
    match store {
        // jogos novos às vezes só têm a imagem de cabeçalho
        Store::Steam => ["library_600x900.jpg", "header.jpg"]
            .map(|file| format!("https://shared.steamstatic.com/store_item_assets/steam/apps/{id}/{file}"))
            .to_vec(),
        Store::Gog => gog::cover_url(id).into_iter().collect(),
        Store::Epic => epic::cover_url(id).into_iter().collect(),
    }
}

fn download(url: &str) -> Res<Vec<u8>> {
    if !allowed(url) {
        return Err("endereço de capa recusado".into());
    }
    net::image(url, MAX_BYTES)
}

/// Grava a capa em `path`; false se nenhuma fonte deu uma imagem válida.
pub(crate) fn fetch(store: Store, id: &str, path: &Path) -> bool {
    // um download por vez: dois pedidos da mesma capa não escrevem o mesmo arquivo
    static LOCK: Mutex<()> = Mutex::new(());
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if path.is_file() {
        return true;
    }
    if !valid_id(store, id) {
        return false;
    }
    let Some(bytes) = urls(store, id).iter().find_map(|url| download(url).ok()) else {
        return false;
    };
    let tmp = path.with_extension("tmp");
    path.parent().is_some_and(|dir| fs::create_dir_all(dir).is_ok())
        && fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_ids_hosts_and_bytes() {
        assert!(valid_id(Store::Steam, "620") && valid_id(Store::Gog, "1104084973"));
        assert!(valid_id(Store::Epic, "0208da63c74542c99e8a0837e4e688c3"));
        for store in Store::ALL {
            for bad in ["", "../x", "1/2", "1?a=b", "a b"] {
                assert!(!valid_id(store, bad), "{bad}");
            }
        }
        assert!(allowed("https://images.gog.com/x.jpg"));
        for bad in [
            "http://images.gog.com/x.jpg",
            "https://images.gog.com.evil.com/x",
            "https://images.gog.com@evil.com/x",
            "https://images.gog.com:8080/x",
            "https://images.gog.com\\@evil.com/x",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
        assert_eq!(mime(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(mime(b"<html>"), None);
    }

    #[test]
    #[ignore = "usa a rede; fontes públicas, sem login"]
    fn public_sources() {
        let dir = std::env::temp_dir().join(format!("tracker-cover-{}", std::process::id()));
        for (store, id) in
            [(Store::Steam, "570"), (Store::Gog, "1104084973"), (Store::Epic, "0208da63c74542c99e8a0837e4e688c3")]
        {
            assert!(fetch(store, id, &dir.join(format!("{}.jpg", store.slug()))), "{}", store.slug());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
