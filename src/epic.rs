//! Epic, pelas APIs não oficiais do launcher (as mesmas do Legendary/Heroic).

use crate::{Achievement, Cache, Fetch, Owned, Progress, Res, Store, Summary, net};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

// Credenciais públicas do cliente do Epic Games Launcher, publicadas pelo Legendary.
const CLIENT_ID: &str = "34a02cf8f4414e29b15921876da36f9a";
const CLIENT_SECRET: &str = "daafbccc737745039dffe53d94fc76cf";
pub const LOGIN_URL: &str = "https://www.epicgames.com/id/login?redirectUrl=https%3A%2F%2Fwww.epicgames.com%2Fid%2Fapi%2Fredirect%3FclientId%3D34a02cf8f4414e29b15921876da36f9a%26responseType%3Dcode";
const TOKEN_URL: &str = "https://account-public-service-prod03.ol.epicgames.com/account/api/oauth/token";
const LIBRARY_URL: &str = "https://library-service.live.use1a.on.epicgames.com/library/api/public/items";
const GRAPHQL_URL: &str = "https://launcher.store.epicgames.com/graphql";
const PLAYTIME_URL: &str = "https://library-service.live.use1a.on.epicgames.com/library/api/public/playtime/account";
const AGENT: &str = "EpicGamesLauncher/14.0.8-22004686+++Portal+Release-Live";

const DEFINITIONS: &str = "query Achievement($sandboxId: String!, $locale: String!) { Achievement { productAchievementsRecordBySandbox(sandboxId: $sandboxId, locale: $locale) { totalAchievements achievements { achievement { name hidden rarity { percent } unlockedDisplayName lockedDisplayName unlockedDescription lockedDescription } } } } }";
const PLAYER: &str = "query PlayerAchievement($epicAccountId: String!, $sandboxId: String!) { PlayerAchievement { playerAchievementGameRecordsBySandbox(epicAccountId: $epicAccountId, sandboxId: $sandboxId) { records { playerAchievements { playerAchievement { achievementName unlocked } } } } } }";
// consulta à parte: um campo recusado derruba a consulta inteira
const DATES: &str = "query PlayerAchievement($epicAccountId: String!, $sandboxId: String!) { PlayerAchievement { playerAchievementGameRecordsBySandbox(epicAccountId: $epicAccountId, sandboxId: $sandboxId) { records { playerAchievements { playerAchievement { achievementName unlockDate } } } } } }";

fn text(v: &Value, key: &str) -> Res<String> {
    v[key].as_str().map(str::to_string).ok_or(format!("Epic: resposta sem {key}"))
}

/// Troca um código ou refresh token por uma sessão e guarda o refresh token novo.
fn token(grant: &str, field: &str, value: &str) -> Res<Value> {
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("{CLIENT_ID}:{CLIENT_SECRET}"));
    let auth = format!("basic {basic}");
    let form = [("grant_type", grant), (field, value), ("token_type", "eg1")];
    let headers = [("Authorization", auth.as_str()), ("User-Agent", AGENT)];
    let json = net::json(TOKEN_URL, net::post_form(TOKEN_URL, &form, &headers))?;
    crate::save_token(Store::Epic, &text(&json, "refresh_token")?)?;
    Ok(json)
}

pub(crate) fn login(code: &str) -> Res<()> {
    token("authorization_code", "code", code).map(drop)
}

struct Session {
    auth: String,
    account: String,
}

/// (namespace, catalogItemId, appName) de tudo que pode ser um jogo.
fn candidates(page: &Value) -> Res<Vec<(String, String, String)>> {
    let records = page["records"].as_array().ok_or("Epic: biblioteca em formato inesperado")?;
    Ok(records
        .iter()
        .filter(|r| r["namespace"] != "ue" && r["sandboxType"] != "PRIVATE")
        .filter_map(|r| {
            let field = |k: &str| r[k].as_str().map(str::to_string);
            Some((field("namespace")?, field("catalogItemId")?, field("appName")?))
        })
        .collect())
}

/// namespace -> [(catalogItemId, appName)]
type Library = BTreeMap<String, Vec<(String, String)>>;

fn library(session: &Session) -> Res<Library> {
    let headers = [("Authorization", session.auth.as_str()), ("User-Agent", AGENT)];
    let mut games = Library::new();
    let mut cursor = String::new();
    loop {
        let mut query = vec![("includeMetadata", "true")];
        if !cursor.is_empty() {
            query.push(("cursor", cursor.as_str()));
        }
        let page = net::json(LIBRARY_URL, net::get(LIBRARY_URL, &query, &headers))?;
        for (namespace, item, app) in candidates(&page)? {
            games.entry(namespace).or_default().push((item, app));
        }
        match page["responseMetadata"]["nextCursor"].as_str() {
            Some(next) if !next.is_empty() && next != cursor => cursor = next.to_string(),
            _ => return Ok(games),
        }
    }
}

/// Título do jogo base; `Ok(None)` = DLC ou mod (fica de fora); `Err` = a resposta não traz o item.
fn base_title(item: &Value) -> Res<Option<String>> {
    let is_mod = item["categories"].as_array().into_iter().flatten().any(|c| c["path"] == "mods");
    if item.get("mainGameItem").is_some() || is_mod {
        return Ok(None);
    }
    item["title"].as_str().map(|t| Some(t.to_string())).ok_or_else(|| "Epic: resposta sem título".into())
}

/// Segundos jogados por appName; vazio se a Epic não responder.
fn playtimes(session: &Session) -> BTreeMap<String, u64> {
    let url = format!("{PLAYTIME_URL}/{}/all", session.account);
    let headers = [("Authorization", session.auth.as_str()), ("User-Agent", AGENT)];
    let json = net::json(PLAYTIME_URL, net::get(&url, &[], &headers)).unwrap_or_default();
    let items = json.as_array().map(Vec::as_slice).unwrap_or_default();
    items.iter().filter_map(|i| Some((i["artifactId"].as_str()?.into(), i["totalTime"].as_u64()?))).collect()
}

/// Soma dos artefatos do jogo; None se a Epic não tem registro de nenhum.
fn minutes(times: &BTreeMap<String, u64>, items: &[(String, String)]) -> Option<u32> {
    let seconds: Vec<u64> = items.iter().filter_map(|(_, app)| times.get(app).copied()).collect();
    (!seconds.is_empty()).then(|| u32::try_from(seconds.iter().sum::<u64>() / 60).unwrap_or(u32::MAX))
}

/// Os jogos e quantos ficaram de fora porque o catálogo não respondeu o título.
fn games(session: &Session, cache: &Cache, report: &dyn Fn(Progress)) -> Res<(Vec<Owned>, usize)> {
    let library = library(session)?;
    let times = playtimes(session);
    let headers = [("Authorization", session.auth.as_str()), ("User-Agent", AGENT)];
    let (mut games, mut unnamed) = (Vec::new(), 0);
    for (i, (namespace, items)) in library.iter().enumerate() {
        report(Progress::step(i + 1, library.len(), "lendo a biblioteca"));
        let mut name = cache.get(namespace).map(|g| g.name.clone());
        let url = format!(
            "https://catalog-public-service-prod06.ol.epicgames.com/catalog/api/shared/namespace/{namespace}/bulk/items"
        );
        let mut lookup_failed = false;
        for (item, _) in items {
            if name.is_some() {
                break;
            }
            let query =
                [("id", item.as_str()), ("includeMainGameDetails", "true"), ("country", "BR"), ("locale", "pt-BR")];
            match net::json(&url, net::get(&url, &query, &headers)).and_then(|json| base_title(&json[item.as_str()])) {
                Ok(title) => name = title,
                Err(e) => {
                    lookup_failed = true;
                    report(Progress::note(format!("{namespace}: {e}")));
                }
            }
        }
        if let Some(name) = name {
            let playtime_min = minutes(&times, items);
            games.push(Owned { id: namespace.clone(), name, may_have: true, playtime_min, ..Default::default() });
        } else if lookup_failed {
            unnamed += 1;
        }
    }
    if games.is_empty() && !library.is_empty() {
        return Err("Epic: não consegui ler o título de nenhum jogo".into());
    }
    Ok((games, unnamed))
}

/// GraphQL pode responder HTTP 200 com erro dentro.
fn graphql(query: &str, variables: Value, auth: Option<&str>) -> Res<Value> {
    let mut headers = vec![("User-Agent", AGENT)];
    if let Some(auth) = auth {
        headers.push(("Authorization", auth));
    }
    let body = json!({"query": query, "variables": variables});
    checked(net::json(GRAPHQL_URL, net::post_json(GRAPHQL_URL, &body, &headers))?)
}

fn checked(json: Value) -> Res<Value> {
    match json["errors"].as_array().and_then(|e| e.first()) {
        Some(error) => Err(format!("Epic: {}", error["message"].as_str().unwrap_or("erro no GraphQL"))),
        None => Ok(json),
    }
}

const CATALOG: &str = "query Cover($namespace: String!) { Catalog { searchStore(namespace: $namespace, count: 20, country: \"BR\", locale: \"pt-BR\") { elements { offerType keyImages { type url } } } } }";

/// Imagem vertical do catálogo público (sem login), do jogo base quando houver.
fn tall_image(json: &Value) -> Option<String> {
    let elements = json["data"]["Catalog"]["searchStore"]["elements"].as_array()?;
    let base = elements.iter().filter(|e| e["offerType"] == "BASE_GAME");
    let url = base.chain(elements).find_map(|e| {
        let images = e["keyImages"].as_array()?;
        ["OfferImageTall", "DieselGameBoxTall", "Thumbnail"]
            .iter()
            .find_map(|kind| images.iter().find(|i| i["type"] == *kind)?["url"].as_str())
    })?;
    // o CDN redimensiona; o original passa de 400 KB
    let resize = url.starts_with("https://cdn1.epicgames.com/") && !url.contains('?');
    Some(if resize { format!("{url}?w=360&h=480&resize=1") } else { url.to_string() })
}

pub(crate) fn cover_url(namespace: &str) -> Option<String> {
    tall_image(&graphql(CATALOG, json!({"namespace": namespace}), None).ok()?)
}

fn definitions(json: &Value) -> Vec<Value> {
    json["data"]["Achievement"]["productAchievementsRecordBySandbox"]["achievements"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| a["achievement"].clone())
        .collect()
}

fn records(player: &Value) -> &Value {
    &player["data"]["PlayerAchievement"]["playerAchievementGameRecordsBySandbox"]["records"]
}

fn player_achievements(player: &Value) -> impl Iterator<Item = &Value> {
    records(player)
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|r| r["playerAchievements"].as_array().into_iter().flatten())
        .map(|a| &a["playerAchievement"])
}

/// `old` vale quando a Epic não traz progresso nenhum (jogo nunca jogado vem com `records: null`).
fn merge(
    portuguese: &[Value],
    english: &[Value],
    player: &Value,
    dates: &Value,
    old: &[Achievement],
) -> Res<Vec<Achievement>> {
    let records = records(player);
    if player["data"].is_null() || !(records.is_null() || records.is_array()) {
        return Err("Epic: progresso em formato inesperado".into());
    }
    let mut unlocked: HashSet<&str> = player_achievements(player)
        .filter(|a| a["unlocked"] == true)
        .filter_map(|a| a["achievementName"].as_str())
        .collect();
    if player_achievements(player).next().is_none() {
        unlocked = old.iter().filter(|a| a.achieved == 1).map(|a| a.id.as_str()).collect();
    }
    let dates: BTreeMap<&str, u64> = player_achievements(dates)
        .filter_map(|a| Some((a["achievementName"].as_str()?, crate::timestamp(a["unlockDate"].as_str()?)?)))
        .collect();
    let pick = |a: &Value, first: &str, second: &str| {
        [first, second].iter().find_map(|k| a[*k].as_str().filter(|s| !s.is_empty())).unwrap_or_default().to_string()
    };
    Ok(portuguese
        .iter()
        .map(|a| {
            let id = a["name"].as_str().unwrap_or_default().to_string();
            let en = english.iter().find(|e| e["name"] == a["name"]);
            Achievement {
                achieved: u8::from(unlocked.contains(id.as_str())),
                unlocked_at: dates.get(id.as_str()).copied().filter(|_| unlocked.contains(id.as_str())),
                rarity: crate::number(&a["rarity"]["percent"]),
                hidden: a["hidden"] == true,
                name: pick(a, "unlockedDisplayName", "lockedDisplayName"),
                description: pick(a, "unlockedDescription", "lockedDescription"),
                english: en.map(|e| pick(e, "unlockedDisplayName", "lockedDisplayName")).unwrap_or_default(),
                id,
            }
        })
        .collect())
}

fn achievements(session: &Session, namespace: &str, old: &[Achievement]) -> Res<Vec<Achievement>> {
    let fetch = |locale: &str| {
        graphql(DEFINITIONS, json!({"sandboxId": namespace, "locale": locale}), None).map(|j| definitions(&j))
    };
    let portuguese = fetch("pt-BR")?;
    if portuguese.is_empty() {
        return Ok(vec![]);
    }
    // falha no inglês ou nas datas não derruba o jogo: o que estava salvo continua valendo
    let english = fetch("en-US").unwrap_or_default();
    let variables = json!({"epicAccountId": session.account, "sandboxId": namespace});
    let player = graphql(PLAYER, variables.clone(), Some(&session.auth))?;
    let any_unlocked = player_achievements(&player).any(|a| a["unlocked"] == true);
    let dates = any_unlocked.then(|| graphql(DATES, variables, Some(&session.auth)).ok()).flatten().unwrap_or_default();
    merge(&portuguese, &english, &player, &dates, old)
}

pub(crate) fn sync(full: bool, report: &dyn Fn(Progress)) -> Res<Summary> {
    let old = crate::token(Store::Epic)?.ok_or("Epic: faça o login primeiro")?;
    let token = token("refresh_token", "refresh_token", &old)
        .map_err(|e| format!("{e} (se persistir, entre de novo na Epic)"))?;
    let session =
        Session { auth: format!("bearer {}", text(&token, "access_token")?), account: text(&token, "account_id")? };
    let cache = crate::load(Store::Epic)?;
    let (games, unnamed) = games(&session, &cache, report)?;
    let path = crate::data_dir().join(Store::Epic.file());
    crate::sync_store(&path, &games, unnamed, full, report, |id, old| match achievements(&session, id, old) {
        Ok(list) => Fetch::Ok(list),
        Err(e) => Fetch::Failed(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_library_and_catalog() {
        let page = json!({"records": [
            {"namespace": "n1", "catalogItemId": "c1", "appName": "a"},
            {"namespace": "ue", "catalogItemId": "c2", "appName": "b"},
            {"namespace": "n3", "catalogItemId": "c3", "appName": "c", "sandboxType": "PRIVATE"}]});
        assert_eq!(candidates(&page).unwrap(), vec![("n1".to_string(), "c1".to_string(), "a".to_string())]);
        let times = BTreeMap::from([("a".to_string(), 90), ("b".to_string(), 60)]);
        let items = [("c1".to_string(), "a".to_string()), ("c2".to_string(), "b".to_string())];
        assert_eq!(minutes(&times, &items), Some(2));
        assert_eq!(minutes(&times, &[("c".to_string(), "z".to_string())]), None);
        assert_eq!(base_title(&json!({"title": "Jogo"})), Ok(Some("Jogo".into())));
        assert_eq!(base_title(&json!({"title": "DLC", "mainGameItem": {}})), Ok(None));
        assert_eq!(base_title(&json!({"title": "Mod", "categories": [{"path": "mods"}]})), Ok(None));
        assert!(base_title(&Value::Null).is_err() && base_title(&json!({})).is_err());
    }

    #[test]
    fn joins_definitions_with_progress() {
        let defs =
            [json!({"name": "A", "unlockedDisplayName": "Um"}), json!({"name": "B", "unlockedDisplayName": "Dois"})];
        let en = [json!({"name": "A", "unlockedDisplayName": "One"})];
        let player = json!({"data": {"PlayerAchievement": {"playerAchievementGameRecordsBySandbox": {"records": [
            {"playerAchievements": [{"playerAchievement": {"achievementName": "A", "unlocked": true}}]}]}}}});
        let dates = json!({"data": {"PlayerAchievement": {"playerAchievementGameRecordsBySandbox": {"records": [
            {"playerAchievements": [{"playerAchievement": {"achievementName": "A", "unlockDate": "1970-01-01T00:00:00.000Z"}}]}]}}}});
        let list = merge(&defs, &en, &player, &dates, &[]).unwrap();
        assert_eq!((list[0].unlocked_at, list[1].unlocked_at), (Some(0), None));
        assert_eq!((list[0].achieved, list[1].achieved, list[0].english.as_str()), (1, 0, "One"));

        // sem registros = nada desbloqueado; resposta sem dados = falha
        let empty = json!({"data": {"PlayerAchievement": {"playerAchievementGameRecordsBySandbox": {"records": []}}}});
        assert_eq!(merge(&defs, &en, &empty, &Value::Null, &[]).unwrap()[0].achieved, 0);
        assert!(merge(&defs, &en, &json!({}), &Value::Null, &[]).is_err());

        // sem progresso (nunca jogado): sincroniza, mantendo o que já estava feito
        for records in [json!(null), json!([])] {
            let player =
                json!({"data": {"PlayerAchievement": {"playerAchievementGameRecordsBySandbox": {"records": records}}}});
            let none = merge(&defs, &en, &player, &Value::Null, &[]).unwrap();
            assert_eq!((none[0].achieved, none[1].achieved), (0, 0));
            let kept = merge(&defs, &en, &player, &Value::Null, &list).unwrap();
            assert_eq!((kept[0].achieved, kept[1].achieved), (1, 0));
        }
        let odd = json!({"data": {"PlayerAchievement": {"playerAchievementGameRecordsBySandbox": {"records": {}}}}});
        assert!(merge(&defs, &en, &odd, &Value::Null, &list).is_err());
        assert!(checked(json!({"errors": [{"message": "x"}], "data": null})).is_err());
    }

    #[test]
    #[ignore = "usa a rede; consulta pública, sem login"]
    fn public_definitions() {
        let vars = json!({"sandboxId": "9773aa1aa54f4f7b80e44bef04986cea", "locale": "pt-BR"});
        let list = definitions(&graphql(DEFINITIONS, vars, None).unwrap());
        println!("{} conquistas; primeira: {}", list.len(), list.first().unwrap_or(&Value::Null));
        assert!(!list.is_empty());
    }
}
