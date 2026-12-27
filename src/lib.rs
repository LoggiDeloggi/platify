//! Lógica do tracker, usada pela CLI e pela janela. Nunca importa `tauri`.

pub mod cover;
pub mod epic;
pub mod gog;
mod net;
pub mod prefs;
pub mod tips;
pub mod view;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::{
    collections::BTreeMap,
    env, fmt, fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const API: &str = "https://api.steampowered.com";
const TOKENS: &str = "tokens.json";

pub type Res<T> = Result<T, String>;
pub type Cache = BTreeMap<String, Game>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Store {
    Steam,
    Gog,
    Epic,
}

impl Store {
    pub const ALL: [Store; 3] = [Store::Steam, Store::Gog, Store::Epic];

    pub fn slug(self) -> &'static str {
        match self {
            Store::Steam => "steam",
            Store::Gog => "gog",
            Store::Epic => "epic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Store::Steam => "Steam",
            Store::Gog => "GOG",
            Store::Epic => "Epic",
        }
    }

    /// Um cache por loja: o sync de uma nunca apaga os jogos de outra.
    pub fn file(self) -> &'static str {
        match self {
            Store::Steam => "tracker.json",
            Store::Gog => "gog.json",
            Store::Epic => "epic.json",
        }
    }

    pub fn parse(slug: &str) -> Option<Store> {
        Store::ALL.into_iter().find(|s| s.slug() == slug)
    }
}

/// Onde ficam .env, tokens e caches: TRACKER_DIR, senão a pasta atual se tiver .env, senão a do projeto.
pub fn data_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(dir) = env::var_os("TRACKER_DIR").filter(|d| !d.is_empty()) {
            return dir.into();
        }
        match env::current_dir() {
            Ok(dir) if dir.join(".env").exists() => dir,
            _ => env!("CARGO_MANIFEST_DIR").into(),
        }
    })
}

/// Só a falta do arquivo vale como "sem logins": outro problema nunca pode virar regravação por cima.
fn read_tokens(path: &Path) -> Res<BTreeMap<String, String>> {
    let name = path.display();
    match fs::read_to_string(path) {
        // sem o texto do serde: ele pode citar o valor, que é um token
        Ok(s) => serde_json::from_str(s.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("{name} corrompido (linha {}, coluna {})", e.line(), e.column())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(format!("não consegui ler {name}: {e}")),
    }
}

/// Há login salvo? (A Steam usa o .env.)
pub fn connected(store: Store) -> bool {
    match store {
        Store::Steam => var("STEAM_API_KEY").and(var("STEAM_ID")).is_ok(),
        // tokens.json ilegível conta como conectada: o sync roda e mostra o erro
        _ => !matches!(token(store), Ok(None)),
    }
}

fn token(store: Store) -> Res<Option<String>> {
    Ok(read_tokens(&data_dir().join(TOKENS))?.remove(store.slug()))
}

fn save_token(store: Store, refresh: &str) -> Res<()> {
    save_token_in(&data_dir().join(TOKENS), store, refresh)
}

fn save_token_in(path: &Path, store: Store, refresh: &str) -> Res<()> {
    let mut all = read_tokens(path)?;
    all.insert(store.slug().into(), refresh.into());
    write(path, &all)
}

/// Um só sync ou login por vez entre processos (os tokens rotacionam).
pub const SYNC_LOCK: &str = "sync.lock";

/// Trava exclusiva entre processos, solta ao fechar o arquivo (inclusive se o processo cair).
/// Já travado = `ErrorKind::WouldBlock`.
pub fn lock_file(path: &Path) -> io::Result<fs::File> {
    let file = fs::File::options().write(true).create(true).truncate(false).open(path)?;
    file.try_lock()?;
    Ok(file)
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Game {
    pub name: String,
    /// None = nunca foi possível buscar; Some(vazio) = jogo sem conquistas.
    pub achievements: Option<Vec<Achievement>>,
    /// None = a loja não informou; Some(0) = nunca jogado.
    #[serde(default)]
    pub playtime_min: Option<u32>,
    /// Minutos nas últimas duas semanas (só Steam).
    #[serde(default)]
    pub recent_min: Option<u32>,
    /// Segundos Unix (só Steam).
    #[serde(default)]
    pub last_played: Option<u64>,
    /// Segundos Unix da última busca de conquistas que deu certo, num sync que terminou bem.
    #[serde(default)]
    pub synced_at: Option<u64>,
    /// Segundos Unix da última vez que as conquistas foram de fato pedidas à loja.
    #[serde(default)]
    pub fetched_at: Option<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Achievement {
    #[serde(rename = "apiname")]
    pub id: String,
    pub achieved: u8,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Nome em inglês, para buscar guias.
    #[serde(default)]
    pub english: String,
    /// Segundos Unix.
    #[serde(default, alias = "unlocktime", deserialize_with = "nonzero")]
    pub unlocked_at: Option<u64>,
    /// Porcentagem de jogadores que têm a conquista (0 a 100).
    #[serde(default)]
    pub rarity: Option<f64>,
    #[serde(default)]
    pub hidden: bool,
}

/// A Steam usa 0 para "sem data".
fn nonzero<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(Option::<u64>::deserialize(d)?.filter(|&t| t > 0))
}

/// Um jogo da biblioteca de uma loja.
#[derive(Debug, Default, PartialEq)]
pub struct Owned {
    pub id: String,
    pub name: String,
    /// false = a loja diz que não há estatísticas.
    pub may_have: bool,
    pub playtime_min: Option<u32>,
    pub recent_min: Option<u32>,
    pub last_played: Option<u64>,
}

/// Andamento do sync. `total == 0` é um aviso sem contagem.
#[derive(Debug, Clone)]
pub struct Progress {
    pub current: usize,
    pub total: usize,
    pub label: String,
}

impl Progress {
    fn step(current: usize, total: usize, label: impl Into<String>) -> Self {
        Progress { current, total, label: label.into() }
    }

    fn note(label: impl Into<String>) -> Self {
        Progress::step(0, 0, label)
    }
}

impl fmt::Display for Progress {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.total {
            0 => f.write_str(&self.label),
            total => write!(f, "[{}/{total}] {}", self.current, self.label),
        }
    }
}

#[derive(Debug)]
enum Fetch {
    Ok(Vec<Achievement>),
    RateLimited,
    Failed(String),
}

fn classify(status: u16, body: &str) -> Fetch {
    let json: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let stats = &json["playerstats"];
    let error = stats["error"].as_str().unwrap_or("");
    if status == 429 {
        Fetch::RateLimited
    } else if error.contains("no stats") {
        Fetch::Ok(vec![])
    } else if error.contains("not public") {
        Fetch::Failed("perfil privado: deixe 'Detalhes dos jogos' como Público na Steam".into())
    } else if status == 401 || (status == 403 && error.is_empty()) {
        Fetch::Failed(format!("HTTP {status}: acesso negado"))
    } else if status == 200 && stats["success"] == true {
        match stats.get("achievements") {
            None => Fetch::Ok(vec![]),
            Some(a) => match Vec::deserialize(a) {
                Ok(list) => Fetch::Ok(list),
                Err(e) => Fetch::Failed(format!("resposta inesperada: {e}")),
            },
        }
    } else {
        Fetch::Failed(format!("HTTP {status} {error}"))
    }
}

struct Steam {
    agent: ureq::Agent,
    key: String,
}

impl Steam {
    fn new(key: String) -> Self {
        Steam { agent: net::agent(), key }
    }

    /// Nunca devolve a URL nos erros: a chave vai na query string.
    fn get(&self, path: &str, query: &[(&str, &str)]) -> Res<(u16, String)> {
        let clean = |e| net::fail(API, e);
        let mut req = self.agent.get(format!("{API}/{path}")).query("key", &self.key);
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut res = req.call().map_err(clean)?;
        let status = res.status().as_u16();
        Ok((status, res.body_mut().read_to_string().map_err(clean)?))
    }

    fn achievements(&self, steamid: &str, appid: u32) -> Fetch {
        let appid = appid.to_string();
        let query = [("steamid", steamid), ("appid", appid.as_str()), ("l", "brazilian")];
        let once = || match self.get("ISteamUserStats/GetPlayerAchievements/v1/", &query) {
            Ok((status, body)) => classify(status, &body),
            Err(e) => Fetch::Failed(e),
        };
        for wait in [5, 30, 120] {
            match once() {
                Fetch::RateLimited => {
                    eprintln!("limite da Steam atingido, esperando {wait}s...");
                    thread::sleep(Duration::from_secs(wait));
                }
                other => return other,
            }
        }
        once()
    }

    /// id da conquista -> (nome em inglês, secreta).
    fn schema(&self, appid: u32) -> Res<BTreeMap<String, (String, bool)>> {
        let list = self.schema_list(appid, "english")?;
        Ok(list
            .iter()
            .filter_map(|a| Some((a["name"].as_str()?.into(), (a["displayName"].as_str()?.into(), a["hidden"] == 1))))
            .collect())
    }

    fn schema_list(&self, appid: u32, language: &str) -> Res<Vec<Value>> {
        let appid = appid.to_string();
        let query = [("appid", appid.as_str()), ("l", language)];
        let (status, body) = self.get("ISteamUserStats/GetSchemaForGame/v2/", &query)?;
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }
        let json: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        Ok(json["game"]["availableGameStats"]["achievements"].as_array().cloned().unwrap_or_default())
    }
}

fn parse_library(body: &str) -> Res<Vec<Owned>> {
    let json: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let games = json["response"]["games"]
        .as_array()
        .ok_or("biblioteca indisponível: confira STEAM_ID e se 'Detalhes dos jogos' está Público")?;
    let minutes = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    Ok(games
        .iter()
        .filter_map(|g| {
            let playtime_min = minutes(&g["playtime_forever"]);
            Some(Owned {
                id: u32::try_from(g["appid"].as_u64()?).ok()?.to_string(),
                name: g["name"].as_str().unwrap_or("?").to_string(),
                may_have: g["has_community_visible_stats"] == true,
                playtime_min,
                // a Steam omite playtime_2weeks quando não houve jogo no período
                recent_min: playtime_min.map(|_| minutes(&g["playtime_2weeks"]).unwrap_or(0)),
                last_played: g["rtime_last_played"].as_u64().filter(|&t| t > 0),
            })
        })
        .collect())
}

fn load_file(path: &Path) -> Res<Cache> {
    let name = path.display();
    match fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| format!("{name} corrompido: {e}")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Cache::new()),
        Err(e) => Err(format!("não consegui ler {name}: {e}")),
    }
}

/// Cache de uma loja; vazio se nunca houve sync.
pub fn load(store: Store) -> Res<Cache> {
    load_file(&data_dir().join(store.file()))
}

/// Grava JSON num temporário e renomeia por cima.
pub fn write<T: Serialize>(path: &Path, value: &T) -> Res<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let json = serde_json::to_string(value).map_err(|e| e.to_string())?;
    fs::write(&tmp, json)
        .and_then(|_| {
            fs::rename(&tmp, path).or_else(|_| {
                thread::sleep(Duration::from_millis(200));
                fs::rename(&tmp, path)
            })
        })
        .map_err(|e| format!("não consegui gravar {}: {e}", path.display()))
}

/// Valor de `NOME=valor` no conteúdo de um .env; aceita aspas e ignora comentários.
fn from_dotenv(content: &str, name: &str) -> Option<String> {
    content.trim_start_matches('\u{feff}').lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then(|| value.trim().trim_matches(['"', '\'']).to_string())
    })
}

fn var(name: &str) -> Res<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| from_dotenv(&fs::read_to_string(data_dir().join(".env")).ok()?, name))
        .filter(|v| !v.is_empty())
        .ok_or(format!("preencha {name} no arquivo .env"))
}

fn now() -> Option<u64> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// "2024-01-01T00:00:00+0000" ou "...00.906Z" em segundos Unix.
fn timestamp(s: &str) -> Option<u64> {
    let num = |range: std::ops::Range<usize>| s.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let seconds = num(11..13)? * 3600 + num(14..16)? * 60 + num(17..19)?;
    let tail = s.get(19..)?;
    let offset = match tail.find(['+', '-']) {
        None => 0,
        Some(i) => {
            let digits: String = tail[i + 1..].chars().filter(char::is_ascii_digit).collect();
            let hhmm: i64 = digits.parse().ok()?;
            let value = hhmm / 100 * 3600 + hhmm % 100 * 60;
            if tail[i..].starts_with('-') { -value } else { value }
        }
    };
    // dias desde 1970 (days_from_civil, de Howard Hinnant)
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from(days * 86_400 + seconds - offset).ok()
}

/// Porcentagem que pode vir como número ou texto.
fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok())
}

/// O que a busca nova não trouxe continua valendo do cache.
fn carry(new: &mut [Achievement], old: &[Achievement]) {
    let old: BTreeMap<&str, &Achievement> = old.iter().map(|a| (a.id.as_str(), a)).collect();
    for a in new {
        let Some(o) = old.get(a.id.as_str()) else { continue };
        a.rarity = a.rarity.or(o.rarity);
        a.hidden |= o.hidden;
        if a.english.is_empty() {
            a.english = o.english.clone();
        }
        if a.achieved == 1 {
            a.unlocked_at = a.unlocked_at.or(o.unlocked_at);
        }
    }
}

/// O que um sync que terminou bem tem a contar.
#[derive(Debug)]
pub struct Summary {
    pub text: String,
    /// Jogos que ficaram sem atualizar.
    pub failed: usize,
}

/// Requisições de jogos ao mesmo tempo. Modesto de propósito: acelera sem provocar o limite das lojas.
/// 1 nos testes, para a ordem ser previsível.
const WORKERS: usize = if cfg!(test) { 1 } else { 6 };

/// Roda `work` sobre `items` em até `workers` threads e entrega cada resultado a `done`, nesta thread,
/// na ordem de chegada. `done` devolve false para parar de começar itens novos.
pub(crate) fn pool<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    work: impl Fn(&T) -> R + Sync,
    mut done: impl FnMut(usize, R) -> bool,
) {
    if workers <= 1 {
        for (i, item) in items.iter().enumerate() {
            if !done(i, work(item)) {
                return;
            }
        }
        return;
    }
    let next = AtomicUsize::new(0);
    let (next, work) = (&next, &work);
    thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel(0);
        for _ in 0..workers.min(items.len()) {
            let send = send.clone();
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { return };
                    // o canal fecha quando `done` pede para parar
                    if send.send((i, work(item))).is_err() {
                        return;
                    }
                }
            });
        }
        drop(send);
        for (i, result) in receive {
            if !done(i, result) {
                break;
            }
        }
    });
}

/// Falhas seguidas, sem nenhum acerto, que indicam problema geral e não de um jogo.
const MAX_IN_A_ROW: usize = 5;

const DAY: u64 = 86_400;

/// No sync automático: vale a pena pedir as conquistas deste jogo de novo?
/// Novo ou jogado desde a última vez: sim. Parado: uma vez por semana (DLC pode trazer conquistas);
/// sem nenhum registro de tempo da loja: uma vez por dia.
fn needs_fetch(game: &Game, item: &Owned, now: u64) -> bool {
    let (Some(list), Some(at)) = (&game.achievements, game.fetched_at) else {
        return true;
    };
    let age = now.saturating_sub(at);
    if list.is_empty() {
        return age >= 7 * DAY;
    }
    let played_since = (item.playtime_min.is_some() && item.playtime_min != game.playtime_min)
        || (item.last_played.is_some() && item.last_played != game.last_played);
    // jogado há pouco: a sessão pode estar aberta, sem o tempo ter mudado
    let playing = item.last_played.is_some_and(|t| now.saturating_sub(t) < 2 * DAY);
    let has_signal = item.playtime_min.is_some() || item.last_played.is_some();
    played_since || playing || age >= if has_signal { 7 * DAY } else { DAY }
}

/// Atualiza o cache em `path`. `full` pede tudo; senão só o que [`needs_fetch`] indicar. `fetch` recebe o id e as conquistas já salvas;
/// `unnamed` são os jogos que ficaram de fora porque o título não pôde ser lido.
fn sync_store(
    path: &Path,
    owned: &[Owned],
    unnamed: usize,
    full: bool,
    report: &dyn Fn(Progress),
    fetch: impl Fn(&str, &[Achievement]) -> Fetch + Sync,
) -> Res<Summary> {
    let mut cache = load_file(path)?;
    if owned.is_empty() && !cache.is_empty() {
        return Err("a loja devolveu a biblioteca vazia; mantive o cache".into());
    }
    cache.retain(|id, _| owned.iter().any(|g| g.id == *id));

    let (mut failed, mut in_a_row, mut skipped) = (0, 0, 0);
    // só ganham `synced_at` se o sync inteiro terminar bem: falha não adianta o "último sync"
    let (mut current, mut ok) = (Vec::new(), 0);
    let mut last_error = String::new();
    let (mut kept, started) = (0, now().unwrap_or_default());
    let mut jobs: Vec<(&Owned, Vec<Achievement>)> = Vec::new();
    for item in owned {
        let game = cache.entry(item.id.clone()).or_default();
        game.name = item.name.clone();
        // decide antes de gravar o tempo novo por cima do antigo
        let due = full || needs_fetch(game, item, started);
        game.playtime_min = item.playtime_min.or(game.playtime_min);
        game.recent_min = item.recent_min.or(game.recent_min);
        game.last_played = item.last_played.or(game.last_played);
        if !item.may_have {
            // não apaga conquistas já salvas se a loja omitir a flag
            game.achievements.get_or_insert_with(Vec::new);
            current.push(item.id.as_str());
            skipped += 1;
        } else if !due {
            current.push(item.id.as_str());
            kept += 1;
        } else {
            // até a busca dar certo, o automático continua devendo este jogo
            game.fetched_at = None;
            jobs.push((item, game.achievements.clone().unwrap_or_default()));
        }
    }

    let before = owned.len() - jobs.len();
    let (mut finished, mut fatal) = (0, None);
    pool(
        &jobs,
        WORKERS,
        |(item, old)| fetch(&item.id, old),
        |i, result| {
            let (item, old) = &jobs[i];
            let name = &item.name;
            finished += 1;
            report(Progress::step(before + finished, owned.len(), name));
            let game = cache.entry(item.id.clone()).or_default();
            let result = match result {
                Fetch::Ok(list) if list.is_empty() && !old.is_empty() => {
                    Fetch::Failed("a loja devolveu uma lista de conquistas vazia".into())
                }
                other => other,
            };
            match result {
                Fetch::Ok(mut list) => {
                    carry(&mut list, old);
                    game.achievements = Some(list);
                    game.fetched_at = now();
                    current.push(item.id.as_str());
                    ok += 1;
                    in_a_row = 0;
                }
                Fetch::RateLimited => {
                    fatal = Some("limite da loja persiste; sincronize mais tarde".to_string());
                    return false;
                }
                Fetch::Failed(e) => {
                    report(Progress::note(format!("{name} falhou (mantive o cache): {e}")));
                    failed += 1;
                    in_a_row += 1;
                    last_error = format!("{name}: {e}");
                    // depois de um acerto, segue até o fim e vale a regra da maioria
                    if in_a_row == MAX_IN_A_ROW && ok == 0 {
                        fatal = Some(format!("{MAX_IN_A_ROW} falhas seguidas, parei. Última: {last_error}"));
                        return false;
                    }
                }
            }
            match write(path, &cache) {
                Ok(()) => true,
                Err(e) => {
                    fatal = Some(e);
                    false
                }
            }
        },
    );
    if let Some(error) = fatal {
        return Err(error);
    }
    write(path, &cache)?;
    if failed + unnamed > ok + kept {
        let mut error = format!("a maioria falhou ({ok} atualizados, {failed} falhas, {unnamed} sem título)");
        if failed > 0 {
            error += &format!(". Última: {last_error}");
        }
        return Err(error);
    }
    let now = now();
    for id in current {
        if let Some(game) = cache.get_mut(id) {
            game.synced_at = now;
        }
    }
    write(path, &cache)?;
    let mut text = format!("{} jogos: {skipped} sem estatísticas, {failed} falhas.", owned.len());
    if kept > 0 {
        text += &format!(" {kept} sem atividade, não relidos.");
    }
    if unnamed > 0 {
        text += &format!(" {unnamed} fora da lista: não consegui ler o título.");
    }
    if failed > 0 {
        text += &format!(" Última falha: {last_error}");
    }
    Ok(Summary { text, failed: failed + unnamed })
}

fn sync_steam_library(full: bool, report: &dyn Fn(Progress)) -> Res<Summary> {
    let steam = Steam::new(var("STEAM_API_KEY")?);
    let steamid = var("STEAM_ID")?;
    let query = [("steamid", steamid.as_str()), ("include_appinfo", "1"), ("include_played_free_games", "1")];
    let (status, body) = steam.get("IPlayerService/GetOwnedGames/v1/", &query)?;
    if status != 200 {
        return Err(format!("GetOwnedGames: HTTP {status} (confira STEAM_API_KEY e STEAM_ID)"));
    }
    let library = parse_library(&body)?;
    sync_store(&data_dir().join(Store::Steam.file()), &library, 0, full, report, |id, old| {
        let Ok(appid) = id.parse() else {
            return Fetch::Failed("appid inválido".into());
        };
        let mut result = steam.achievements(&steamid, appid);
        if let Fetch::Ok(list) = &mut result {
            // o schema só é pedido quando falta algum nome em inglês
            let missing = list.iter().any(|a| !old.iter().any(|o| o.id == a.id && !o.english.is_empty()));
            if let Some(schema) = missing.then(|| steam.schema(appid).ok()).flatten() {
                for a in list {
                    if let Some((english, hidden)) = schema.get(&a.id) {
                        a.english = english.clone();
                        a.hidden = *hidden;
                    }
                }
            }
        }
        result
    })
}

/// O jogo da busca da loja com o mesmo título; senão o título mais longo que começa o nosso
/// ("Rise of the Tomb Raider" para "... 20 Year Celebration").
fn best_match(wanted: &str, found: &Value) -> Option<u32> {
    let wanted = normalize(wanted);
    let items = found["items"].as_array()?;
    let (_, id) = items
        .iter()
        .filter_map(|i| Some((normalize(i["name"].as_str()?), i["id"].as_u64()?)))
        .filter(|(name, _)| *name == wanted || (name.len() >= 8 && wanted.starts_with(name.as_str())))
        .max_by_key(|(name, _)| name.len())?;
    u32::try_from(id).ok()
}

/// Lista de conquistas da Steam para um jogo de outra loja, tudo por fazer.
pub(crate) fn steam_list(title: &str) -> Res<(u32, Vec<Achievement>)> {
    let steam = Steam::new(var("STEAM_API_KEY")?);
    let url = "https://store.steampowered.com/api/storesearch/";
    let mut appid = None;
    for term in [title, title.split(':').next().unwrap_or(title)] {
        let found = net::json(url, net::get(url, &[("term", term), ("cc", "br"), ("l", "english")], &[]))?;
        appid = best_match(title, &found);
        if appid.is_some() {
            break;
        }
    }
    let appid = appid.ok_or("não achei este jogo na Steam")?;
    let english = steam.schema(appid)?;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let mut list: Vec<Achievement> = steam
        .schema_list(appid, "brazilian")?
        .iter()
        .filter_map(|a| {
            let id = a["name"].as_str()?;
            Some(Achievement {
                id: id.into(),
                name: text(&a["displayName"]),
                description: text(&a["description"]),
                english: english.get(id).map(|e| e.0.clone()).unwrap_or_default(),
                hidden: a["hidden"] == 1,
                ..Default::default()
            })
        })
        .collect();
    if list.is_empty() {
        return Err("este jogo não tem conquistas na Steam".into());
    }
    let percents = format!("{API}/ISteamUserStats/GetGlobalAchievementPercentagesForApp/v2/");
    // sem raridade a lista ainda serve
    if let Ok(json) = net::json(&percents, net::get(&percents, &[("gameid", &appid.to_string())], &[])) {
        apply_rarity(&mut list, &json);
    }
    Ok((appid, list))
}

/// Aplica as porcentagens globais; devolve quantas conquistas casaram.
fn apply_rarity(list: &mut [Achievement], json: &Value) -> usize {
    let global = json["achievementpercentages"]["achievements"].as_array().map(Vec::as_slice).unwrap_or_default();
    let percents: BTreeMap<&str, f64> =
        global.iter().filter_map(|g| Some((g["name"].as_str()?, number(&g["percent"])?))).collect();
    let mut matched = 0;
    for a in list {
        if let Some(p) = percents.get(a.id.as_str()) {
            a.rarity = Some(*p);
            matched += 1;
        }
    }
    matched
}

/// Raridade dos jogos já salvos. Não usa chave, então funciona mesmo com o resto em 401.
fn steam_rarity(report: &dyn Fn(Progress)) -> Res<String> {
    let path = data_dir().join(Store::Steam.file());
    let mut cache = load_file(&path)?;
    let url = format!("{API}/ISteamUserStats/GetGlobalAchievementPercentagesForApp/v2/");
    let mut games: Vec<_> =
        cache.iter_mut().filter(|(_, g)| g.achievements.as_ref().is_some_and(|l| !l.is_empty())).collect();
    let (count, mut matched, mut total, mut in_a_row, mut finished) = (games.len(), 0, 0, 0, 0);
    let ids: Vec<String> = games.iter().map(|(id, _)| id.to_string()).collect();
    pool(
        &ids,
        WORKERS,
        |id| net::json(&url, net::get(&url, &[("gameid", id.as_str())], &[])),
        |i, result| {
            let game = &mut games[i].1;
            finished += 1;
            report(Progress::step(finished, count, format!("raridade: {}", game.name)));
            let list = game.achievements.as_deref_mut().unwrap_or_default();
            total += list.len();
            match result {
                Ok(json) => {
                    matched += apply_rarity(list, &json);
                    in_a_row = 0;
                }
                Err(e) => {
                    report(Progress::note(format!("{}: {e}", game.name)));
                    in_a_row += 1;
                }
            }
            in_a_row < MAX_IN_A_ROW
        },
    );
    if count > 0 {
        write(&path, &cache)?;
    }
    Ok(format!("raridade em {matched} de {total} conquistas"))
}

/// Sincroniza uma loja; devolve o resumo. Quem chama segura o [`SYNC_LOCK`].
pub fn sync(store: Store, full: bool, report: &dyn Fn(Progress)) -> Res<Summary> {
    match store {
        Store::Steam => {
            let library = sync_steam_library(full, report);
            // a raridade custa uma chamada por jogo: só no sync pedido por você
            if !full {
                return library;
            }
            let rarity = steam_rarity(report).unwrap_or_else(|e| format!("raridade falhou: {e}"));
            library.map(|s| Summary { text: format!("{} {rarity}.", s.text), ..s })
        }
        Store::Gog => gog::sync(full, report),
        Store::Epic => epic::sync(full, report),
    }
}

/// Aceita a URL final (?code=...), o JSON da Epic (authorizationCode) ou o código puro.
pub fn extract_code(input: &str) -> Option<String> {
    let input = input.trim();
    let code = if let Some((_, rest)) = input.split_once("authorizationCode") {
        // tolera o texto de visualizadores de JSON, com rótulos ou sem aspas
        rest.split(|c: char| !c.is_ascii_alphanumeric())
            .find(|run| run.len() == 32 && run.chars().all(|c| c.is_ascii_hexdigit()))?
            .to_string()
    } else if let Some((_, rest)) = input.split_once("code=") {
        rest.split(['&', '#']).next()?.to_string()
    } else {
        input.trim_matches('"').to_string()
    };
    let valid = !code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~".contains(c));
    valid.then_some(code)
}

/// Login com o texto colado pelo usuário.
pub fn login(store: Store, text: &str) -> Res<()> {
    let code = extract_code(text).ok_or("não achei o código no que foi colado")?;
    match store {
        Store::Gog => gog::login(&code),
        Store::Epic => epic::login(&code),
        Store::Steam => Err("a Steam usa o .env".into()),
    }
}

/// (desbloqueadas, total) de um jogo, loja, id e nome.
pub type Row = ((usize, usize), Store, String, String);

/// Jogos com conquistas de todas as lojas, do mais completo ao menos.
pub fn rows() -> Res<Vec<Row>> {
    let mut rows = Vec::new();
    for store in Store::ALL {
        for (id, game) in load(store)? {
            if let Some(p) = progress(&game) {
                rows.push((p, store, id, game.name));
            }
        }
    }
    rows.sort_by(|a, b| percent(b.0).total_cmp(&percent(a.0)).then_with(|| a.3.cmp(&b.3)));
    Ok(rows)
}

/// (desbloqueadas, total); None quando não há conquistas ou dados.
pub fn progress(game: &Game) -> Option<(usize, usize)> {
    let list = game.achievements.as_ref().filter(|l| !l.is_empty())?;
    Some((list.iter().filter(|a| a.achieved == 1).count(), list.len()))
}

pub fn percent((done, total): (usize, usize)) -> f64 {
    done as f64 * 100.0 / total as f64
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn guide_url(appid: u32, achievement: &str) -> String {
    format!(
        "https://steamcommunity.com/app/{appid}/guides/?searchText={}&browsefilter=toprated&requiredtags%5B%5D=Achievements",
        encode(achievement)
    )
}

pub fn web_url(game: &str, achievement: &str) -> String {
    let query = format!("{game} \"{achievement}\" achievement guide");
    format!("https://duckduckgo.com/?q={}", encode(&query))
}

fn normalize(title: &str) -> String {
    title.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// appid para os guias da Steam: o próprio, ou o de um jogo de mesmo título na biblioteca Steam.
pub fn steam_appid(store: Store, id: &str, name: &str) -> Option<u32> {
    if store == Store::Steam {
        return id.parse().ok();
    }
    let wanted = normalize(name);
    load(Store::Steam).ok()?.into_iter().find(|(_, g)| normalize(&g.name) == wanted).and_then(|(id, _)| id.parse().ok())
}

/// Termo de busca por conquista: o nome em inglês quando há.
pub fn search_terms(store: Store, id: &str, game: &Game) -> Res<BTreeMap<String, String>> {
    let saved: BTreeMap<String, String> = game
        .achievements
        .iter()
        .flatten()
        .filter(|a| !a.english.is_empty())
        .map(|a| (a.id.clone(), a.english.clone()))
        .collect();
    // cache da Steam anterior ao inglês salvo no sync: busca na hora
    if store == Store::Steam && saved.is_empty() {
        let appid = id.parse().map_err(|_| "appid inválido")?;
        let schema = Steam::new(var("STEAM_API_KEY")?).schema(appid)?;
        return Ok(schema.into_iter().map(|(id, (name, _))| (id, name)).collect());
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_responses() {
        let ok = r#"{"playerstats":{"success":true,"achievements":[{"apiname":"A","achieved":1,"unlocktime":5},{"apiname":"B","achieved":0,"unlocktime":0}]}}"#;
        let Fetch::Ok(list) = classify(200, ok) else { panic!() };
        assert_eq!((list[0].unlocked_at, list[1].unlocked_at), (Some(5), None));
        let game = Game { name: "g".into(), achievements: Some(list), ..Default::default() };
        assert_eq!(progress(&game), Some((1, 2)));
        assert_eq!(percent((1, 2)), 50.0);

        let none = r#"{"playerstats":{"error":"Requested app has no stats","success":false}}"#;
        assert!(matches!(classify(400, none), Fetch::Ok(l) if l.is_empty()));
        let private = r#"{"playerstats":{"error":"Profile is not public","success":false}}"#;
        assert!(matches!(classify(403, private), Fetch::Failed(_)));
        assert!(matches!(classify(403, "<html>Forbidden</html>"), Fetch::Failed(_)));
        assert!(matches!(classify(429, ""), Fetch::RateLimited));
        // falha nunca vira "sem conquistas": o sync mantém o cache
        assert!(matches!(classify(500, ""), Fetch::Failed(_)));
        assert!(matches!(classify(200, "lixo"), Fetch::Failed(_)));
    }

    #[test]
    fn unknown_or_empty_has_no_percentage() {
        for achievements in [None, Some(vec![])] {
            assert_eq!(progress(&Game { achievements, ..Default::default() }), None);
        }
    }

    fn temp(test: &str) -> PathBuf {
        let path = env::temp_dir().join(format!("tracker-{test}-{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        path
    }

    fn owned(n: usize) -> Vec<Owned> {
        (0..n)
            .map(|i| Owned { id: i.to_string(), name: format!("g{i}"), may_have: true, ..Default::default() })
            .collect()
    }

    fn one() -> Fetch {
        Fetch::Ok(vec![Achievement { id: "A".into(), achieved: 1, ..Default::default() }])
    }

    fn last_sync(path: &Path) -> Option<u64> {
        load_file(path).unwrap().values().filter_map(|g| g.synced_at).max()
    }

    /// Cache com `n` jogos, uma conquista feita em cada, sincronizado em 7.
    fn seeded(test: &str, n: usize) -> PathBuf {
        let path = temp(test);
        let game = |i: usize| {
            let Fetch::Ok(list) = one() else { unreachable!() };
            (
                i.to_string(),
                Game { name: format!("g{i}"), achievements: Some(list), synced_at: Some(7), ..Default::default() },
            )
        };
        write(&path, &(0..n).map(game).collect::<Cache>()).unwrap();
        path
    }

    #[test]
    fn empty_answers_never_replace_the_cache() {
        let path = seeded("empty", 2);
        let before = fs::read_to_string(&path).unwrap();
        // biblioteca vazia
        assert!(sync_store(&path, &[], 0, true, &|_| {}, |_, _| one()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        // lista de conquistas vazia: falha só daquele jogo
        let empty_first = |id: &str, _: &[Achievement]| if id == "0" { Fetch::Ok(vec![]) } else { one() };
        let summary = sync_store(&path, &owned(2), 0, true, &|_| {}, empty_first).unwrap();
        assert_eq!(summary.failed, 1);
        assert_eq!(progress(&load_file(&path).unwrap()["0"]), Some((1, 1)));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn failed_sync_does_not_advance_last_sync() {
        let path = seeded("failed", 8);
        // tudo falha, mesmo com menos jogos que o limite
        assert!(sync_store(&path, &owned(2), 0, true, &|_| {}, |_, _| Fetch::Failed("x".into())).is_err());
        // maioria falhou, mesmo com acertos antes
        let path = seeded("failed", 8);
        let later = |id: &str, _: &[Achievement]| if id < "3" { one() } else { Fetch::Failed("x".into()) };
        assert!(sync_store(&path, &owned(8), 0, true, &|_| {}, later).is_err());
        assert_eq!(last_sync(&path), Some(7));
        // títulos não lidos também contam para a maioria
        assert!(sync_store(&path, &owned(1), 2, true, &|_| {}, |_, _| one()).is_err());
        assert_eq!(last_sync(&path), Some(7));
        // falha isolada ainda é sucesso, e o título não lido entra na conta
        let summary =
            sync_store(
                &path,
                &owned(8),
                2,
                true,
                &|_| {},
                |id, _| if id == "0" { Fetch::Failed("x".into()) } else { one() },
            )
            .unwrap();
        assert_eq!(summary.failed, 3);
        assert!(summary.text.contains("2 fora da lista"));
        assert!(last_sync(&path) > Some(7));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn five_in_a_row_abort_only_before_the_first_success() {
        let path = temp("row");
        let calls = AtomicUsize::new(0);
        assert!(
            sync_store(&path, &owned(20), 0, true, &|_| {}, |_, _| {
                calls.fetch_add(1, Ordering::Relaxed);
                Fetch::Failed("x".into())
            })
            .is_err()
        );
        assert_eq!(calls.load(Ordering::Relaxed), 5);
        calls.store(0, Ordering::Relaxed);
        let summary = sync_store(&path, &owned(20), 0, true, &|_| {}, |id, _| {
            calls.fetch_add(1, Ordering::Relaxed);
            if (1..=6).contains(&id.parse().unwrap()) { Fetch::Failed("x".into()) } else { one() }
        })
        .unwrap();
        assert_eq!((calls.load(Ordering::Relaxed), summary.failed), (20, 6));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn games_without_stats_are_stamped_on_success_only() {
        let path = seeded("nostats", 2);
        let mut games = owned(2);
        games[0].may_have = false;
        assert!(sync_store(&path, &games, 0, true, &|_| {}, |_, _| Fetch::Failed("x".into())).is_err());
        assert_eq!(load_file(&path).unwrap()["0"].synced_at, Some(7));
        sync_store(&path, &games, 0, true, &|_| {}, |_, _| one()).unwrap();
        assert!(load_file(&path).unwrap()["0"].synced_at > Some(7));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn broken_tokens_are_never_overwritten() {
        let path = temp("tokens");
        assert!(read_tokens(&path).unwrap().is_empty());
        fs::write(&path, "\u{feff}{\"gog\":\"a\"}").unwrap();
        save_token_in(&path, Store::Epic, "b").unwrap();
        assert_eq!(read_tokens(&path).unwrap().len(), 2);
        fs::write(&path, "\"segredo\"").unwrap();
        let error = save_token_in(&path, Store::Epic, "b").unwrap_err();
        assert!(error.contains("corrompido") && !error.contains("segredo"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "\"segredo\"");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn lock_is_exclusive_until_dropped() {
        let path = temp("lock");
        let held = lock_file(&path).unwrap();
        assert_eq!(lock_file(&path).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        drop(held);
        assert!(lock_file(&path).is_ok());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn save_overwrites_existing_cache() {
        let path = env::temp_dir().join(format!("platify-test-{}.json", std::process::id()));
        let mut cache = Cache::new();
        write(&path, &cache).unwrap();
        cache.insert("620".into(), Game { name: "Portal 2".into(), ..Default::default() });
        write(&path, &cache).unwrap();
        let read = load_file(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(read["620"].name, "Portal 2");
    }

    #[test]
    fn loads_cache_from_previous_version() {
        let old =
            r#"{"620":{"name":"Portal 2","achievements":[{"apiname":"A","achieved":1,"name":"a","description":""}]}}"#;
        let cache: Cache = serde_json::from_str(old).unwrap();
        assert_eq!(progress(&cache["620"]), Some((1, 1)));
        assert_eq!(cache["620"].playtime_min, None);
        assert_eq!(normalize("Portal 2™"), normalize("PORTAL 2"));
    }

    #[test]
    fn keeps_what_a_new_fetch_lacks() {
        let a = |id: &str, achieved| Achievement { id: id.into(), achieved, ..Default::default() };
        let old =
            [Achievement { rarity: Some(3.0), english: "One".into(), unlocked_at: Some(9), hidden: true, ..a("A", 1) }];
        let mut new = [a("A", 1), a("B", 0)];
        carry(&mut new, &old);
        assert_eq!((new[0].rarity, new[0].unlocked_at, new[0].hidden), (Some(3.0), Some(9), true));
        assert_eq!((new[0].english.as_str(), new[1].rarity), ("One", None));

        let global = serde_json::json!({"achievementpercentages":{"achievements":[
            {"name":"A","percent":"12.5"},{"name":"B","percent":7}]}});
        assert_eq!(apply_rarity(&mut new, &global), 2);
        assert_eq!((new[0].rarity, new[1].rarity), (Some(12.5), Some(7.0)));
    }

    #[test]
    fn reads_timestamps() {
        assert_eq!(timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(timestamp("2024-01-01T00:00:00+0000"), Some(1_704_067_200));
        assert_eq!(timestamp("2024-01-01T01:00:00.906+01:00"), Some(1_704_067_200));
        assert_eq!(timestamp("2024-03-01T00:00:00.906Z"), Some(1_709_251_200));
        assert_eq!(timestamp("ontem"), None);
    }

    #[test]
    fn reads_dotenv() {
        let env = "\u{feff}# comentário\nSTEAM_ID=123\r\nSTEAM_API_KEY = \"abc\"\n";
        assert_eq!(from_dotenv(env, "STEAM_ID").as_deref(), Some("123"));
        assert_eq!(from_dotenv(env, "STEAM_API_KEY").as_deref(), Some("abc"));
        assert_eq!(from_dotenv(env, "OUTRA"), None);
    }

    #[test]
    fn library_and_links() {
        let body = r#"{"response":{"games":[{"appid":620,"name":"Portal 2","has_community_visible_stats":true,"playtime_forever":0,"rtime_last_played":0}]}}"#;
        let owned = Owned {
            id: "620".into(),
            name: "Portal 2".into(),
            may_have: true,
            playtime_min: Some(0),
            recent_min: Some(0),
            last_played: None,
        };
        assert_eq!(parse_library(body).unwrap(), vec![owned]);
        assert!(parse_library(r#"{"response":{}}"#).is_err());
        assert_eq!(encode("Still Alive & é"), "Still%20Alive%20%26%20%C3%A9");
    }

    #[test]
    fn matches_store_titles() {
        let found = serde_json::json!({"items":[
            {"id":1,"name":"Rise"}, {"id":391220,"name":"Rise of the Tomb Raider™"}, {"id":3,"name":"Tomb Raider"}]});
        assert_eq!(best_match("Rise of the Tomb Raider: 20 Year Celebration", &found), Some(391220));
        assert_eq!(best_match("Tomb Raider", &found), Some(3));
        assert_eq!(best_match("Outro Jogo", &found), None);
    }

    /// Rede e chave de verdade: `cargo test -- --ignored live_steam_list`.
    #[test]
    #[ignore]
    fn live_steam_list() {
        for title in ["Rise of the Tomb Raider: 20 Year Celebration", "Shadow of the Tomb Raider: Definitive Edition"] {
            let (appid, list) = steam_list(title).unwrap();
            println!("{title}: appid {appid}, {} conquistas", list.len());
            for a in list.iter().filter(|a| ["Desbravadora", "Mulher do povo", "Compulsiva"].contains(&a.name.as_str()))
            {
                println!("  achei: {}", a.name);
            }
        }
    }

    #[test]
    fn extracts_login_codes() {
        let url = "https://embed.gog.com/on_login_success?origin=client&code=Ab-1_2";
        assert_eq!(extract_code(url).as_deref(), Some("Ab-1_2"));
        let hex = "0123456789abcdef0123456789abcdef";
        for text in [
            format!(r#"{{"redirectUrl":"x?code=zz","authorizationCode":"{hex}","sid":null}}"#),
            format!(r#"JSON Raw {{"authorizationCode":"{hex}"}}"#),
            format!("redirectUrl x?code=zz authorizationCode {hex} sid null"),
        ] {
            assert_eq!(extract_code(&text).as_deref(), Some(hex));
        }
        assert_eq!(extract_code(" \"f00d\" ").as_deref(), Some("f00d"));
        assert_eq!(extract_code(r#"{"authorizationCode":null}"#), None);
        assert_eq!(extract_code("duas palavras"), None);
    }

    #[test]
    fn automatic_sync_only_asks_for_what_may_have_changed() {
        let now = 100 * DAY;
        let item = |playtime, last| Owned { playtime_min: playtime, last_played: last, ..Default::default() };
        let game = |list: Vec<Achievement>, age: u64| Game {
            achievements: Some(list),
            fetched_at: Some(now - age),
            playtime_min: Some(10),
            last_played: Some(1),
            ..Default::default()
        };
        let some = || vec![Achievement::default()];
        assert!(needs_fetch(&Game::default(), &item(None, None), now), "jogo novo");
        assert!(!needs_fetch(&game(some(), 60), &item(Some(10), Some(1)), now), "parado");
        assert!(needs_fetch(&game(some(), 60), &item(Some(11), Some(1)), now), "jogou");
        assert!(needs_fetch(&game(some(), 60), &item(Some(10), Some(now - 60)), now), "jogando agora");
        assert!(needs_fetch(&game(some(), DAY), &item(None, None), now), "sem registro, um dia");
        assert!(!needs_fetch(&game(vec![], DAY), &item(Some(11), None), now), "sem conquistas");
        assert!(needs_fetch(&game(vec![], 7 * DAY), &item(None, None), now), "sem conquistas, uma semana");
    }

    #[test]
    fn pool_runs_everything_in_parallel_and_can_stop() {
        let items: Vec<usize> = (0..50).collect();
        let mut seen = [false; 50];
        pool(
            &items,
            6,
            |&n| n * 2,
            |i, double| {
                assert_eq!(double, i * 2);
                seen[i] = true;
                true
            },
        );
        assert!(seen.iter().all(|&s| s));
        let calls = AtomicUsize::new(0);
        let mut received = 0;
        pool(
            &items,
            4,
            |_| calls.fetch_add(1, Ordering::Relaxed),
            |_, _| {
                received += 1;
                received < 3
            },
        );
        assert_eq!(received, 3);
        assert!(calls.load(Ordering::Relaxed) < 10, "parou de começar itens novos");
    }
}
