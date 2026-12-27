//! Dicas da comunidade, sem servidor: cada dica é uma issue pública do repositório e os votos são
//! as reações 👍 e 👎 dela. A lista é guardada em `tips.json`.

use crate::{Res, net};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const REPO: &str = "LoggiDeloggi/platify";
/// Com tantos 👎 a dica é tratada como troll e vai para o fim.
const TROLL: u64 = 100;
/// A API do GitHub sem login permite 60 consultas por hora.
const FRESH_SECS: u64 = 30 * 60;
const MAX_PAGES: u32 = 5;
const MAX_TEXT: usize = 2000;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Tip {
    pub number: u64,
    pub store: String,
    pub game: String,
    pub achievement: String,
    pub text: String,
    pub author: String,
    pub up: u64,
    pub down: u64,
    pub troll: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    fetched_at: u64,
    tips: Vec<Tip>,
}

/// Separa o marcador `<!-- platify {...} -->` do texto escrito pela pessoa.
fn parse(issue: &Value) -> Option<Tip> {
    if issue.get("pull_request").is_some() {
        return None;
    }
    let mut rest = issue["body"].as_str()?;
    let (mut marker, mut text) = (None, String::new());
    while let Some((before, comment)) = rest.split_once("<!--") {
        let (inside, after) = comment.split_once("-->")?;
        if let Some(found) = inside.trim().strip_prefix("platify ") {
            marker = marker.or(serde_json::from_str::<Value>(found).ok());
        }
        text.push_str(before);
        rest = after;
    }
    text.push_str(rest);
    let marker = marker?;
    let text: String = text.trim().chars().take(MAX_TEXT).collect();
    if text.is_empty() {
        return None;
    }
    let down = issue["reactions"]["-1"].as_u64().unwrap_or(0);
    Some(Tip {
        number: issue["number"].as_u64()?,
        store: marker["store"].as_str()?.into(),
        game: marker["game"].as_str()?.into(),
        achievement: marker["achievement"].as_str()?.into(),
        text,
        author: issue["user"]["login"].as_str().unwrap_or("alguém").into(),
        up: issue["reactions"]["+1"].as_u64().unwrap_or(0),
        down,
        troll: down >= TROLL,
    })
}

/// Melhores primeiro (👍 menos 👎); trolls sempre no fim.
fn sort(tips: &mut [Tip]) {
    tips.sort_by_key(|t| (t.troll, std::cmp::Reverse(t.up as i64 - t.down as i64), t.number));
}

fn fetch() -> Res<Vec<Tip>> {
    let url = format!("https://api.github.com/repos/{REPO}/issues");
    let headers = [("User-Agent", "platify"), ("Accept", "application/vnd.github+json")];
    let mut tips = Vec::new();
    for page in 1..=MAX_PAGES {
        let page = page.to_string();
        let query = [("state", "open"), ("per_page", "100"), ("page", page.as_str())];
        let issues = net::json(&url, net::get(&url, &query, &headers))?;
        let issues = issues.as_array().ok_or("o GitHub respondeu em formato inesperado")?;
        tips.extend(issues.iter().filter_map(parse));
        if issues.len() < 100 {
            break;
        }
    }
    sort(&mut tips);
    Ok(tips)
}

/// Dicas de um jogo. Sem rede, serve a última lista salva; sem nenhuma, é erro (nunca lista vazia).
pub fn for_game(store: &str, game: &str) -> Res<Vec<Tip>> {
    let path = crate::data_dir().join("tips.json");
    let saved: Option<Cache> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let now = crate::now().unwrap_or_default();
    let tips = match saved {
        Some(c) if now.saturating_sub(c.fetched_at) < FRESH_SECS => c.tips,
        saved => match fetch() {
            Ok(tips) => {
                crate::write(&path, &Cache { fetched_at: now, tips: tips.clone() })?;
                tips
            }
            Err(e) => saved.ok_or(e)?.tips,
        },
    };
    Ok(tips.into_iter().filter(|t| t.store == store && t.game == game).collect())
}

/// Página do GitHub já preenchida para a pessoa escrever a dica.
pub fn new_url(store: &str, game: &str, achievement: &str, title: &str) -> String {
    // `>` escapado para nenhum id conseguir fechar o comentário
    let marker =
        json!({ "store": store, "game": game, "achievement": achievement }).to_string().replace('>', "\\u003e");
    let body = format!("<!-- platify {marker} -->\n<!-- Escreva sua dica abaixo. Esta linha não aparece. -->\n\n");
    let title = format!("[dica] {title}");
    format!("https://github.com/{REPO}/issues/new?title={}&body={}", crate::encode(&title), crate::encode(&body))
}

pub fn issue_url(number: u64) -> String {
    format!("https://github.com/{REPO}/issues/{number}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(number: u64, up: u64, down: u64, body: &str) -> Value {
        json!({ "number": number, "body": body, "user": { "login": "a" }, "reactions": { "+1": up, "-1": down } })
    }

    #[test]
    fn reads_issues_and_leaves_trolls_last() {
        let body = "<!-- platify {\"store\":\"gog\",\"game\":\"1\",\"achievement\":\"A--\\u003eB\"} -->\n<!-- x -->\nUse a tocha.";
        let mut tips: Vec<Tip> =
            [issue(1, 500, 100, body), issue(2, 1, 0, body), issue(3, 9, 2, body)].iter().filter_map(parse).collect();
        sort(&mut tips);
        assert_eq!(tips.iter().map(|t| t.number).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!((tips[0].text.as_str(), tips[0].achievement.as_str()), ("Use a tocha.", "A-->B"));
        assert!(tips[2].troll && !tips[0].troll);

        assert_eq!(parse(&issue(4, 0, 0, "um bug qualquer")), None);
        let empty = "<!-- platify {\"store\":\"gog\",\"game\":\"1\",\"achievement\":\"A\"} -->";
        assert_eq!(parse(&issue(5, 0, 0, empty)), None);
        assert!(
            new_url("gog", "1", "A", "Jogo: X")
                .starts_with("https://github.com/LoggiDeloggi/platify/issues/new?title=")
        );
    }
}
