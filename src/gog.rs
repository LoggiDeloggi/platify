//! GOG, pela API não oficial que o Galaxy (e o Heroic/comet) usa.

use crate::{Achievement, Fetch, Owned, Progress, Res, Store, Summary, net};
use serde_json::Value;
use std::io::Read;

// Credenciais públicas do cliente GOG Galaxy, as mesmas publicadas por projetos abertos.
const CLIENT_ID: &str = "46899977096215655";
const CLIENT_SECRET: &str = "9d85c43b1482497dbbce61f6e4aa173a433796eeae2ca8c5f6129f2dc4de46d9";
const REDIRECT: &str = "https://embed.gog.com/on_login_success?origin=client";
pub const LOGIN_URL: &str = "https://auth.gog.com/auth?client_id=46899977096215655&redirect_uri=https%3A%2F%2Fembed.gog.com%2Fon_login_success%3Forigin%3Dclient&response_type=code&layout=client2";
const TOKEN_URL: &str = "https://auth.gog.com/token";

fn text(v: &Value, key: &str) -> Res<String> {
    v[key].as_str().map(str::to_string).ok_or(format!("GOG: resposta sem {key}"))
}

pub(crate) fn login(code: &str) -> Res<()> {
    let query = [
        ("client_id", CLIENT_ID),
        ("client_secret", CLIENT_SECRET),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", REDIRECT),
    ];
    let token = net::json(TOKEN_URL, net::get(TOKEN_URL, &query, &[]))?;
    crate::save_token(Store::Gog, &text(&token, "refresh_token")?)
}

struct Session {
    access: String,
    refresh: String,
    user: String,
}

fn session() -> Res<Session> {
    let old = crate::token(Store::Gog)?.ok_or("GOG: faça o login primeiro")?;
    let query = [
        ("client_id", CLIENT_ID),
        ("client_secret", CLIENT_SECRET),
        ("grant_type", "refresh_token"),
        ("refresh_token", old.as_str()),
    ];
    let token = net::json(TOKEN_URL, net::get(TOKEN_URL, &query, &[]))
        .map_err(|e| format!("{e} (se persistir, entre de novo na GOG)"))?;
    let refresh = text(&token, "refresh_token")?;
    // o token antigo pode deixar de valer: grava o novo antes de qualquer outra chamada
    crate::save_token(Store::Gog, &refresh)?;
    Ok(Session { access: text(&token, "access_token")?, user: text(&token, "user_id")?, refresh })
}

/// Título do jogo; `Ok(None)` = DLC, pacote ou oculto (fica de fora); `Err` = a resposta não diz o que é.
fn title(entry: &Value) -> Res<Option<String>> {
    let missing = || "GOG: resposta sem título".to_string();
    let kind = entry["type"].as_str().ok_or_else(missing)?;
    if !matches!(kind, "game" | "mod") || entry["game"]["visible_in_library"] == false {
        return Ok(None);
    }
    ["*", "en-US"]
        .iter()
        .find_map(|k| entry["title"][*k].as_str().or_else(|| entry["game"]["title"][*k].as_str()))
        .map(|t| Some(t.to_string()))
        .ok_or_else(missing)
}

/// Capa vertical do catálogo público (gamesdb), sem login.
pub(crate) fn cover_url(id: &str) -> Option<String> {
    let url = format!("https://gamesdb.gog.com/platforms/gog/external_releases/{id}");
    let entry = net::json(&url, net::get(&url, &[], &[])).ok()?;
    let format = entry["game"]["vertical_cover"]["url_format"].as_str()?;
    Some(format.replace("{formatter}", "_glx_vertical_cover").replace("{ext}", "jpg"))
}

fn owned(session: &Session) -> Res<Vec<String>> {
    let url = format!("https://galaxy-library.gog.com/users/{}/releases", session.user);
    let auth = format!("Bearer {}", session.access);
    let (mut ids, mut page) = (Vec::new(), String::new());
    loop {
        let query: &[(&str, &str)] = if page.is_empty() { &[] } else { &[("page_token", page.as_str())] };
        let json = net::json(&url, net::get(&url, query, &[("Authorization", &auth)]))?;
        let items = json["items"].as_array().ok_or("GOG: biblioteca em formato inesperado")?;
        ids.extend(
            items
                .iter()
                .filter(|i| i["platform_id"] == "gog")
                .filter_map(|i| i["external_id"].as_str().map(str::to_string)),
        );
        match json["next_page_token"].as_str() {
            Some(next) if !next.is_empty() && next != page => page = next.to_string(),
            _ => return Ok(ids),
        }
    }
}

/// O manifesto vem comprimido (zlib ou gzip) e às vezes puro.
fn manifest(bytes: &[u8]) -> Res<Value> {
    let mut plain = Vec::new();
    let result = match bytes {
        [b'{', ..] => {
            plain = bytes.to_vec();
            Ok(0)
        }
        [0x1f, 0x8b, ..] => flate2::read::GzDecoder::new(bytes).read_to_end(&mut plain),
        _ => flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut plain),
    };
    result.map_err(|_| "GOG: não consegui descomprimir o manifesto")?;
    serde_json::from_slice(&plain).map_err(|_| "GOG: manifesto inválido".into())
}

/// Cada jogo tem um client próprio; None quando ele não usa o Galaxy.
fn game_client(id: &str) -> Res<Option<(String, String)>> {
    let url = format!("https://content-system.gog.com/products/{id}/os/windows/builds");
    let (status, body) = net::get(&url, &[("generation", "2"), ("_version", "2")], &[])?;
    if status == 404 {
        return Ok(None);
    }
    let builds = net::json(&url, Ok((status, body)))?;
    let items = builds["items"].as_array().map(Vec::as_slice).unwrap_or_default();
    let gen2 = || items.iter().filter(|b| b["generation"] == 2);
    let Some(build) = gen2().find(|b| b["branch"].is_null()).or_else(|| gen2().next()) else {
        return Ok(None);
    };
    let link = build["urls"][0]["url"].as_str().ok_or("GOG: build sem link")?;
    let (status, body) = net::get(link, &[], &[])?;
    if status != 200 {
        return Err(format!("GOG: manifesto respondeu HTTP {status}"));
    }
    let m = manifest(&body)?;
    Ok(m["clientId"].as_str().zip(m["clientSecret"].as_str()).map(|(i, s)| (i.into(), s.into())))
}

fn parse_achievements(json: &Value) -> Res<Vec<Achievement>> {
    let items = json["items"].as_array().ok_or("GOG: conquistas em formato inesperado")?;
    if json["total_count"].as_u64().is_some_and(|total| total > items.len() as u64) {
        return Err("GOG: lista de conquistas veio incompleta".into());
    }
    let field = |a: &Value, k: &str| a[k].as_str().unwrap_or_default().to_string();
    Ok(items
        .iter()
        .map(|a| Achievement {
            id: field(a, "achievement_key"),
            achieved: u8::from(!a["date_unlocked"].is_null()),
            name: field(a, "name"),
            description: field(a, "description"),
            english: String::new(),
            unlocked_at: a["date_unlocked"].as_str().and_then(crate::timestamp),
            rarity: crate::number(&a["rarity"]),
            hidden: a["visible"] == false,
        })
        .collect())
}

fn achievements(session: &Session, id: &str) -> Res<Vec<Achievement>> {
    let Some((client, secret)) = game_client(id)? else {
        return Ok(vec![]);
    };
    let query = [
        ("client_id", client.as_str()),
        ("client_secret", secret.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", session.refresh.as_str()),
        ("without_new_session", "1"),
    ];
    // token só deste jogo: o refresh_token principal não é substituído por ele
    let token = net::json(TOKEN_URL, net::get(TOKEN_URL, &query, &[]))?;
    let auth = format!("Bearer {}", text(&token, "access_token")?);
    let url = format!("https://gameplay.gog.com/clients/{client}/users/{}/achievements", session.user);
    let fetch = |locale: &str| -> Res<Vec<Achievement>> {
        let headers = [("Authorization", auth.as_str()), ("X-Gog-Lc", locale)];
        let (status, body) = net::get(&url, &[], &headers)?;
        if status == 404 {
            return Ok(vec![]);
        }
        parse_achievements(&net::json(&url, Ok((status, body)))?)
    };
    let mut list = fetch("pt-BR")?;
    if !list.is_empty() {
        // falha no inglês não derruba o jogo: o nome salvo antes continua valendo
        let english = fetch("en-US").unwrap_or_default();
        for a in &mut list {
            if let Some(e) = english.iter().find(|e| e.id == a.id) {
                a.english = e.name.clone();
            }
        }
    }
    Ok(list)
}

/// Minutos jogados pelo Galaxy; None se a GOG não informar.
fn playtime(session: &Session, id: &str) -> Option<u32> {
    let url = format!("https://gameplay.gog.com/games/{id}/users/{}/sessions", session.user);
    let auth = format!("Bearer {}", session.access);
    let json = net::json(&url, net::get(&url, &[], &[("Authorization", &auth)])).ok()?;
    u32::try_from(json["time_sum"].as_u64()?).ok()
}

/// (título, ou None se não for um jogo; minutos jogados)
type Lookup = (Res<Option<String>>, Option<u32>);

pub(crate) fn sync(full: bool, report: &dyn Fn(Progress)) -> Res<Summary> {
    let session = session()?;
    let cache = crate::load(Store::Gog)?;
    let ids = owned(&session)?;
    let (mut games, mut unnamed) = (Vec::new(), 0);
    // título e horas de cada jogo, vários ao mesmo tempo; a ordem da biblioteca é mantida
    let mut read: Vec<Option<Lookup>> = ids.iter().map(|_| None).collect();
    let mut finished = 0;
    crate::pool(
        &ids,
        crate::WORKERS,
        |id| {
            let name = match cache.get(id) {
                Some(game) => Ok(Some(game.name.clone())),
                None => {
                    let url = format!("https://gamesdb.gog.com/platforms/gog/external_releases/{id}");
                    net::json(&url, net::get(&url, &[], &[])).and_then(|entry| title(&entry))
                }
            };
            let playtime_min = matches!(name, Ok(Some(_))).then(|| playtime(&session, id)).flatten();
            (name, playtime_min)
        },
        |i, result| {
            finished += 1;
            report(Progress::step(finished, ids.len(), "lendo a biblioteca"));
            read[i] = Some(result);
            true
        },
    );
    for (id, result) in ids.iter().zip(read) {
        match result {
            Some((Ok(Some(name)), playtime_min)) => {
                games.push(Owned { id: id.clone(), name, may_have: true, playtime_min, ..Default::default() });
            }
            Some((Err(e), _)) => {
                report(Progress::note(format!("{id}: {e}")));
                unnamed += 1;
            }
            _ => {}
        }
    }
    if games.is_empty() && !ids.is_empty() {
        return Err("GOG: não consegui ler o título de nenhum jogo".into());
    }
    let path = crate::data_dir().join(Store::Gog.file());
    crate::sync_store(&path, &games, unnamed, full, report, |id, _| match achievements(&session, id) {
        Ok(list) => Fetch::Ok(list),
        Err(e) => Fetch::Failed(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn reads_compressed_and_plain_manifests() {
        let raw = br#"{"clientId":"1"}"#;
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        zlib.write_all(raw).unwrap();
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        gzip.write_all(raw).unwrap();
        for bytes in [raw.to_vec(), zlib.finish().unwrap(), gzip.finish().unwrap()] {
            assert_eq!(manifest(&bytes).unwrap()["clientId"], "1");
        }
        assert!(manifest(b"lixo").is_err());
    }

    #[test]
    fn parses_achievements_and_titles() {
        let body = json!({"total_count": 2, "items": [
            {"achievement_key": "A", "name": "a", "date_unlocked": "2024-01-01T00:00:00+0000"},
            {"achievement_key": "B", "name": "b", "date_unlocked": null}]});
        let list = parse_achievements(&body).unwrap();
        assert_eq!((list[0].achieved, list[1].achieved), (1, 0));
        assert_eq!((list[0].unlocked_at, list[1].unlocked_at), (Some(1_704_067_200), None));
        assert!(parse_achievements(&json!({"total_count": 5, "items": []})).is_err());

        assert_eq!(title(&json!({"type": "game", "title": {"*": "Jogo"}})), Ok(Some("Jogo".into())));
        assert_eq!(title(&json!({"type": "dlc", "title": {"*": "Extra"}})), Ok(None));
        assert_eq!(title(&json!({"type": "game", "game": {"visible_in_library": false}})), Ok(None));
        for bad in [json!({}), json!({"type": "game"})] {
            assert!(title(&bad).is_err(), "{bad}");
        }
    }
}
