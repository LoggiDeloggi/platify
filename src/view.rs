//! O contrato com a interface (ver dev/API.md): uma função pública por comando, sem `tauri`.

use crate::prefs::{self, AchievementPrefs, Entry, GamePrefs, Prefs, View};
use crate::{Cache, Game, Progress, Store};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    cmp::Ordering,
    fmt,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    thread,
};

const RECENT_SECS: u64 = 14 * 86_400;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Auth,
    Network,
    Busy,
    Corrupt,
    NotFound,
    Invalid,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Error {
    pub code: Code,
    pub message: String,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Error { code, message: message.into() }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.message)
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(Code::Invalid, message)
}

fn not_found(message: impl Into<String>) -> Error {
    Error::new(Code::NotFound, message)
}

/// Os erros da lógica são texto; o código sai das frases que ela usa.
fn classify(message: String) -> Error {
    let has = |list: &[&str]| list.iter().any(|s| message.contains(s));
    // a ordem importa: falha de rede no refresh também sugere "entre de novo"
    let code = if has(&["falha de rede", "limite da loja", "o título de nenhum", "HTTP 5", "HTTP 429"]) {
        Code::Network
    } else if has(&["corrompido", "não consegui gravar", "não consegui ler "]) {
        Code::Corrupt
    } else if has(&["no arquivo .env", "login", "entre de novo", "HTTP 401", "HTTP 403", "STEAM_", "perfil privado"]) {
        Code::Auth
    } else {
        Code::Network
    };
    Error { code, message }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Key {
    pub store: String,
    pub id: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Hardest {
    pub id: String,
    pub name: String,
    pub rarity: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct GameRow {
    pub key: Key,
    pub name: String,
    pub done: usize,
    pub total: usize,
    /// "ok" | "no_achievements" | "no_data"
    pub state: String,
    /// "yes" | "no" | "unknown"
    pub played: String,
    pub playing: bool,
    pub pinned: bool,
    pub hidden: bool,
    pub playtime_min: Option<u32>,
    pub last_activity: Option<u64>,
    pub hardest_left: Option<Hardest>,
    /// Rastreadas ainda não feitas.
    pub tracked: usize,
    pub has_cover: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Achievement {
    pub id: String,
    pub name: String,
    pub description: String,
    pub hidden: bool,
    pub done: bool,
    pub unlocked_at: Option<u64>,
    pub rarity: Option<f64>,
    pub tracked: bool,
    pub order: u32,
    pub note: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Tracked {
    pub key: Key,
    pub name: String,
    pub steam_guides: bool,
    pub achievement: Achievement,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Account {
    pub store: String,
    pub connected: bool,
    pub last_sync: Option<u64>,
    pub error: Option<Error>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Library {
    pub games: Vec<GameRow>,
    /// "Jogando agora", já em ordem.
    pub playing_now: Vec<Key>,
    /// Mais perto da platina, já em ordem.
    pub closest: Vec<Key>,
    pub tracked: Vec<Tracked>,
    pub accounts: Vec<Account>,
    pub view: View,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct GameDetail {
    pub game: GameRow,
    pub prefs: GamePrefs,
    pub achievements: Vec<Achievement>,
    pub steam_guides: bool,
    /// Lista emprestada da Steam, marcada à mão.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct SyncStatus {
    pub running: bool,
    pub store: Option<String>,
    pub current: usize,
    pub total: usize,
    pub label: String,
    /// Jogos que ficaram sem atualizar nas lojas que terminaram bem.
    pub failed: usize,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Login {
        store: String,
    },
    Env {},
    GameGuides {
        key: Key,
    },
    Guide {
        key: Key,
        achievement: String,
        site: Site,
    },
    /// Abre o GitHub para escrever uma dica.
    NewTip {
        key: Key,
        achievement: String,
    },
    /// Abre uma dica para votar.
    Tip {
        number: u64,
    },
}

#[derive(Deserialize, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Site {
    Steam,
    Web,
}

/// O que a janela deve abrir.
#[derive(Debug, PartialEq)]
pub enum Opened {
    Url(String),
    File(PathBuf),
}

#[derive(Serialize, Debug, Clone)]
#[serde(untagged)]
pub enum Event {
    Progress(SyncStatus),
    Done(SyncStatus),
    Error(Account),
}

impl Event {
    pub fn name(&self) -> &'static str {
        match self {
            Event::Progress(_) => "sync:progress",
            Event::Done(_) => "sync:done",
            Event::Error(_) => "sync:error",
        }
    }
}

// ---------------------------------------------------------------- dados

fn store(slug: &str) -> Result<Store, Error> {
    Store::parse(slug).ok_or_else(|| invalid("loja: steam, gog ou epic"))
}

fn index(store: Store) -> usize {
    Store::ALL.iter().position(|s| *s == store).unwrap_or_default()
}

/// Nome do arquivo da capa em covers/ (e em http://cover.localhost/).
pub fn cover_name(key: &Key) -> String {
    let id: String = key.id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    format!("{}-{id}.jpg", key.store)
}

/// Tudo que as funções leem de fora, para os testes usarem uma pasta temporária.
struct World {
    dir: PathBuf,
    now: u64,
    connected: [bool; 3],
}

struct Data<'a> {
    world: &'a World,
    caches: [Result<Cache, Error>; 3],
    prefs: Prefs,
}

impl World {
    fn real() -> Self {
        World {
            dir: crate::data_dir().into(),
            now: crate::now().unwrap_or_default(),
            connected: Store::ALL.map(crate::connected),
        }
    }

    fn cache(&self, store: Store) -> Result<Cache, Error> {
        crate::load_file(&self.dir.join(store.file())).map_err(|m| Error::new(Code::Corrupt, m))
    }

    fn prefs_path(&self) -> PathBuf {
        self.dir.join(prefs::FILE)
    }

    fn data(&self) -> Result<Data<'_>, Error> {
        let mut caches = Store::ALL.map(|s| self.cache(s));
        let prefs = prefs::load(&self.prefs_path())?;
        // lista manual entra só onde a loja não mandou nada: a de verdade sempre vence
        for (store, cache) in Store::ALL.into_iter().zip(&mut caches) {
            for (id, game) in cache.iter_mut().flatten() {
                let Some(entry) = prefs.entry(store.slug(), id).filter(|e| !e.manual.is_empty()) else { continue };
                if game.achievements.as_ref().is_none_or(Vec::is_empty) {
                    let mut list = entry.manual.clone();
                    for a in &mut list {
                        a.achieved = entry.achievements.get(&a.id).is_some_and(|p| p.done).into();
                    }
                    game.achievements = Some(list);
                }
            }
        }
        Ok(Data { world: self, caches, prefs })
    }
}

impl Data<'_> {
    fn game(&self, key: &Key) -> Result<(Store, &Game), Error> {
        let store = store(&key.store)?;
        let cache = self.caches[index(store)].as_ref().map_err(Clone::clone)?;
        let game = cache.get(&key.id).ok_or_else(|| not_found("jogo não está no cache"))?;
        Ok((store, game))
    }

    fn steam_appid(&self, store: Store, id: &str, name: &str) -> Option<u32> {
        if store == Store::Steam {
            return id.parse().ok();
        }
        if let Some(appid) = self.prefs.entry(store.slug(), id).and_then(|e| e.steam_appid) {
            return Some(appid);
        }
        let wanted = crate::normalize(name);
        let steam = self.caches[index(Store::Steam)].as_ref().ok()?;
        steam.iter().find(|(_, g)| crate::normalize(&g.name) == wanted)?.0.parse().ok()
    }

    fn row(&self, key: Key, game: &Game) -> GameRow {
        let entry = self.prefs.entry(&key.store, &key.id);
        let mine = entry.map(|e| e.game.clone()).unwrap_or_default();
        let list = game.achievements.as_deref().unwrap_or_default();
        let done = list.iter().filter(|a| a.achieved == 1).count();
        let state = match &game.achievements {
            None => "no_data",
            Some(l) if l.is_empty() => "no_achievements",
            Some(_) => "ok",
        };
        let unlocked = list.iter().filter(|a| a.achieved == 1).filter_map(|a| a.unlocked_at).max();
        let last_activity = game.last_played.max(unlocked);
        let played = match mine.played.as_deref() {
            Some(manual @ ("yes" | "no")) => manual,
            _ if done > 0 || game.playtime_min.unwrap_or(0) > 0 || game.last_played.is_some() => "yes",
            _ if game.playtime_min == Some(0) => "no",
            _ => "unknown",
        };
        let hardest_left = list
            .iter()
            .filter(|a| a.achieved != 1)
            .filter_map(|a| Some((a, a.rarity?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(a, rarity)| Hardest { id: a.id.clone(), name: name_of(a), rarity });
        let tracked = list
            .iter()
            .filter(|a| a.achieved != 1)
            .filter(|a| entry.and_then(|e| e.achievements.get(&a.id)).is_some_and(|p| p.tracked))
            .count();
        let recent = last_activity.is_some_and(|t| t.saturating_add(RECENT_SECS) >= self.world.now);
        GameRow {
            name: game.name.clone(),
            done,
            total: list.len(),
            state: state.into(),
            played: played.into(),
            playing: mine.playing || recent,
            pinned: mine.playing,
            hidden: mine.hidden,
            playtime_min: game.playtime_min,
            last_activity,
            hardest_left,
            tracked,
            has_cover: self.world.dir.join("covers").join(cover_name(&key)).is_file(),
            key,
        }
    }
}

fn name_of(a: &crate::Achievement) -> String {
    if a.name.is_empty() { a.id.clone() } else { a.name.clone() }
}

fn achievement(a: &crate::Achievement, entry: Option<&Entry>) -> Achievement {
    let mine = entry.and_then(|e| e.achievements.get(&a.id)).cloned().unwrap_or_default();
    Achievement {
        id: a.id.clone(),
        name: name_of(a),
        description: a.description.clone(),
        hidden: a.hidden,
        done: a.achieved == 1,
        unlocked_at: a.unlocked_at,
        rarity: a.rarity,
        tracked: mine.tracked,
        order: mine.order,
        note: mine.note,
    }
}

// ---------------------------------------------------------------- ordenação

/// Sem valor vai sempre para o fim, nas duas direções.
fn by<T: PartialOrd>(a: Option<T>, b: Option<T>, desc: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let order = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
            if desc { order.reverse() } else { order }
        }
        (a, b) => b.is_some().cmp(&a.is_some()),
    }
}

fn by_name(a: &GameRow, b: &GameRow) -> Ordering {
    a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.key.store.cmp(&b.key.store))
}

fn hardest(row: &GameRow) -> Option<f64> {
    row.hardest_left.as_ref().map(|h| h.rarity)
}

/// Em andamento primeiro (menos faltando, depois a que falta menos rara), 100%, sem conquistas, sem dados.
fn closest(a: &GameRow, b: &GameRow) -> Ordering {
    let class = |r: &GameRow| match r.state.as_str() {
        "ok" if r.done < r.total => 0,
        "ok" => 1,
        "no_achievements" => 2,
        _ => 3,
    };
    class(a)
        .cmp(&class(b))
        .then_with(|| (a.total - a.done).cmp(&(b.total - b.done)))
        .then_with(|| by(hardest(a), hardest(b), true))
        .then_with(|| by_name(a, b))
}

fn sort_games(rows: &mut [GameRow], sort: &str) {
    let Some((column, direction)) = sort.rsplit_once('_') else {
        return rows.sort_by(closest);
    };
    let desc = direction == "desc";
    let value = |r: &GameRow| -> Option<f64> {
        let ok = r.state == "ok";
        match column {
            "progress" => ok.then(|| r.done as f64 / r.total as f64),
            "missing" => ok.then(|| (r.total - r.done) as f64),
            "hardest" => hardest(r),
            "playtime" => r.playtime_min.map(f64::from),
            "activity" => r.last_activity.map(|t| t as f64),
            "pinned" => Some(u8::from(r.pinned).into()),
            _ => None,
        }
    };
    rows.sort_by(|a, b| {
        let order = match column {
            "name" => by(Some(a.name.to_lowercase()), Some(b.name.to_lowercase()), desc),
            "store" => by(Some(&a.key.store), Some(&b.key.store), desc),
            _ => by(value(a), value(b), desc),
        };
        order.then_with(|| by_name(a, b))
    });
}

fn sort_achievements(list: &mut [Achievement], sort: &str) {
    let name = |a: &Achievement| Some(a.name.to_lowercase());
    list.sort_by(|a, b| {
        let order = match sort {
            "rarity_asc" => by(a.rarity, b.rarity, false),
            "name_asc" => by(name(a), name(b), false),
            "name_desc" => by(name(a), name(b), true),
            "date_desc" => by(a.unlocked_at, b.unlocked_at, true),
            "date_asc" => by(a.unlocked_at, b.unlocked_at, false),
            _ => by(a.rarity, b.rarity, true),
        };
        order.then_with(|| by(name(a), name(b), false))
    });
}

fn check_view(v: &View) -> Result<(), Error> {
    let one = |field: &str, value: &str, allowed: &[&str]| {
        allowed.contains(&value).then_some(()).ok_or_else(|| invalid(format!("{field} inválido: {value}")))
    };
    one("store", &v.store, &["all", "steam", "gog", "epic"])?;
    for (field, value) in
        [("unplayed", &v.unplayed), ("completed", &v.completed), ("no_achievements", &v.no_achievements)]
    {
        one(field, value, &["hide", "show"])?;
    }
    let sorts = ["name", "store", "progress", "missing", "hardest", "playtime", "activity", "pinned"];
    let column = v.sort.strip_suffix("_asc").or_else(|| v.sort.strip_suffix("_desc"));
    if v.sort != "closest" && !column.is_some_and(|c| sorts.contains(&c)) {
        return Err(invalid(format!("sort inválido: {}", v.sort)));
    }
    let ach = ["rarity_desc", "rarity_asc", "name_asc", "name_desc", "date_desc", "date_asc"];
    one("ach_sort", &v.ach_sort, &ach)
}

/// Aplica só os campos presentes em `patch`; campo desconhecido ou de tipo errado é `invalid`.
fn overlay<T: Serialize + DeserializeOwned>(current: &T, patch: &Value) -> Result<T, Error> {
    let mut merged = serde_json::to_value(current).map_err(|e| invalid(e.to_string()))?;
    let (Some(target), Some(patch)) = (merged.as_object_mut(), patch.as_object()) else {
        return Err(invalid("esperava um objeto"));
    };
    for (k, v) in patch {
        *target.get_mut(k).ok_or_else(|| invalid(format!("campo desconhecido: {k}")))? = v.clone();
    }
    serde_json::from_value(merged).map_err(|e| invalid(e.to_string()))
}

// ---------------------------------------------------------------- estado em memória

static STATUS: Mutex<SyncStatus> =
    Mutex::new(SyncStatus { running: false, store: None, current: 0, total: 0, label: String::new(), failed: 0 });
/// Último erro de sync ou login de cada loja (não sobrevive a reabrir).
static ERRORS: Mutex<[Option<Error>; 3]> = Mutex::new([None, None, None]);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Um só sync ou login por vez, aqui ou em outro processo; solta mesmo com panic.
struct Busy {
    _lock: std::fs::File,
}

impl Busy {
    fn acquire(dir: &Path) -> Result<Busy, Error> {
        match crate::lock_file(&dir.join(crate::SYNC_LOCK)) {
            Ok(file) => Ok(Busy { _lock: file }),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                Err(Error::new(Code::Busy, "já há um sync ou login em andamento"))
            }
            Err(e) => Err(Error::new(Code::Corrupt, format!("não consegui gravar {}: {e}", crate::SYNC_LOCK))),
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        lock(&STATUS).running = false;
    }
}

fn account(world: &World, store: Store, cache: &Result<Cache, Error>) -> Account {
    let i = index(store);
    Account {
        store: store.slug().into(),
        connected: world.connected[i],
        last_sync: cache.as_ref().ok().and_then(|c| c.values().filter_map(|g| g.synced_at).max()),
        error: cache.as_ref().err().cloned().or_else(|| lock(&ERRORS)[i].clone()),
    }
}

/// Estado e último erro de uma loja.
pub fn account_status(slug: &str) -> Result<Account, Error> {
    let (world, store) = (World::real(), store(slug)?);
    Ok(account(&world, store, &world.cache(store)))
}

// ---------------------------------------------------------------- comandos

pub fn library_get() -> Result<Library, Error> {
    library(&World::real())
}

fn library(world: &World) -> Result<Library, Error> {
    let data = world.data()?;
    let (mut games, mut tracked, mut accounts) = (Vec::new(), Vec::new(), Vec::new());
    for (store, cache) in Store::ALL.into_iter().zip(&data.caches) {
        accounts.push(account(world, store, cache));
        for (id, game) in cache.iter().flatten() {
            let key = Key { store: store.slug().into(), id: id.clone() };
            let entry = data.prefs.entry(&key.store, id);
            for a in game.achievements.iter().flatten() {
                let a = achievement(a, entry);
                if a.tracked {
                    let steam_guides = data.steam_appid(store, id, &game.name).is_some();
                    tracked.push(Tracked { key: key.clone(), name: game.name.clone(), steam_guides, achievement: a });
                }
            }
            games.push(data.row(key, game));
        }
    }
    tracked.sort_by(|a, b| {
        (a.name.to_lowercase(), &a.key.store, a.achievement.order, &a.achievement.name).cmp(&(
            b.name.to_lowercase(),
            &b.key.store,
            b.achievement.order,
            &b.achievement.name,
        ))
    });

    let mut near: Vec<&GameRow> =
        games.iter().filter(|r| r.state == "ok" && r.done < r.total && !r.hidden && r.played != "no").collect();
    near.sort_by(|a, b| closest(a, b));
    let closest = near.into_iter().map(|r| r.key.clone()).collect();

    // sem fixar, só entra quem ainda tem o que caçar
    let mut now: Vec<&GameRow> = games
        .iter()
        .filter(|r| !r.hidden && (r.pinned || (r.playing && r.state == "ok" && r.done < r.total)))
        .collect();
    now.sort_by(|a, b| {
        b.pinned.cmp(&a.pinned).then_with(|| by(a.last_activity, b.last_activity, true)).then_with(|| by_name(a, b))
    });
    let playing_now = now.into_iter().map(|r| r.key.clone()).collect();

    sort_games(&mut games, &data.prefs.view.sort);
    Ok(Library { games, playing_now, closest, tracked, accounts, view: data.prefs.view })
}

pub fn game_get(key: &Key) -> Result<GameDetail, Error> {
    detail(&World::real(), key)
}

fn detail(world: &World, key: &Key) -> Result<GameDetail, Error> {
    let data = world.data()?;
    let (store, game) = data.game(key)?;
    let entry = data.prefs.entry(&key.store, &key.id);
    let mut achievements: Vec<_> = game.achievements.iter().flatten().map(|a| achievement(a, entry)).collect();
    sort_achievements(&mut achievements, &data.prefs.view.ach_sort);
    let manual =
        entry.and_then(|e| e.manual.first()).is_some_and(|first| achievements.iter().any(|a| a.id == first.id));
    Ok(GameDetail {
        manual,
        game: data.row(key.clone(), game),
        prefs: entry.map(|e| e.game.clone()).unwrap_or_default(),
        achievements,
        steam_guides: data.steam_appid(store, &key.id, &game.name).is_some(),
    })
}

/// `patch`: qualquer subconjunto de {playing, hidden, played, note}.
pub fn game_prefs_set(key: &Key, patch: &Value) -> Result<GameRow, Error> {
    set_game(&World::real(), key, patch)
}

fn set_game(world: &World, key: &Key, patch: &Value) -> Result<GameRow, Error> {
    // só grava chaves que existem no cache
    world.data()?.game(key)?;
    prefs::update(&world.prefs_path(), |p| {
        let entry = p.entry_mut(&key.store, &key.id);
        let new: GamePrefs = overlay(&entry.game, patch)?;
        if !matches!(new.played.as_deref(), None | Some("yes" | "no")) {
            return Err(invalid("played: \"yes\", \"no\" ou null"));
        }
        entry.game = new;
        Ok(())
    })?;
    let data = world.data()?;
    Ok(data.row(key.clone(), data.game(key)?.1))
}

/// Traz a lista de conquistas da Steam para um jogo sem lista na própria loja. Bloqueia na rede.
pub fn steam_list_attach(key: &Key) -> Result<(), Error> {
    let world = World::real();
    let name = {
        let data = world.data()?;
        let (store, game) = data.game(key)?;
        if store == Store::Steam || game.achievements.as_ref().is_some_and(|l| !l.is_empty()) {
            return Err(invalid("este jogo já tem a lista da própria loja"));
        }
        game.name.clone()
    };
    let (appid, list) = crate::steam_list(&name).map_err(classify)?;
    prefs::update(&world.prefs_path(), |p| {
        let entry = p.entry_mut(&key.store, &key.id);
        (entry.steam_appid, entry.manual) = (Some(appid), list);
        Ok(())
    })
}

/// `patch`: qualquer subconjunto de {tracked, order, note, done}.
pub fn achievement_prefs_set(key: &Key, achievement: &str, patch: &Value) -> Result<Achievement, Error> {
    set_achievement(&World::real(), key, achievement, patch)
}

fn set_achievement(world: &World, key: &Key, id: &str, patch: &Value) -> Result<Achievement, Error> {
    let data = world.data()?;
    let cached = data
        .game(key)?
        .1
        .achievements
        .iter()
        .flatten()
        .find(|a| a.id == id)
        .ok_or_else(|| not_found("conquista não está no cache"))?;
    prefs::update(&world.prefs_path(), |p| {
        let entry = p.entry_mut(&key.store, &key.id);
        let old = entry.achievements.get(id).cloned().unwrap_or_default();
        let mut new: AchievementPrefs = overlay(&old, patch)?;
        // rastreada agora e sem posição: vai para o fim da lista do jogo
        if new.tracked && !old.tracked && patch.get("order").is_none() {
            let last = entry.achievements.values().filter(|a| a.tracked).map(|a| a.order).max();
            new.order = last.map_or(1, |n| n.saturating_add(1));
        }
        let done = new.done;
        entry.achievements.insert(id.into(), new);
        let mut saved = achievement(cached, Some(entry));
        if !entry.manual.is_empty() {
            saved.done = done;
        }
        Ok(saved)
    })
}

/// `patch`: qualquer subconjunto de View.
pub fn view_set(patch: &Value) -> Result<View, Error> {
    set_view(&World::real(), patch)
}

fn set_view(world: &World, patch: &Value) -> Result<View, Error> {
    prefs::update(&world.prefs_path(), |p| {
        let new: View = overlay(&p.view, patch)?;
        check_view(&new)?;
        p.view = new.clone();
        Ok(new)
    })
}

pub fn sync_status() -> SyncStatus {
    lock(&STATUS).clone()
}

/// Sincroniza em outra thread e avisa por `emit`. Sem loja: a Steam e as que têm login.
/// Atalho salvo da sobreposição.
pub fn hotkey() -> String {
    prefs::load(&World::real().prefs_path()).map_or_else(|_| prefs::View::default().hotkey, |p| p.view.hotkey)
}

/// Intervalo do sync automático em minutos; 0 = desligado (ou prefs.json ilegível).
pub fn auto_minutes() -> u32 {
    match prefs::load(&World::real().prefs_path()).map(|p| p.view.auto_minutes) {
        Ok(0) | Err(_) => 0,
        Ok(minutes) => minutes.max(5),
    }
}

pub fn sync_start(only: Option<&str>, auto: bool, emit: impl Fn(Event) + Send + 'static) -> Result<(), Error> {
    let only = only.map(store).transpose()?;
    let busy = Busy::acquire(crate::data_dir())?;
    *lock(&STATUS) = SyncStatus {
        running: true,
        store: only.map(|s| s.slug().into()),
        label: "buscando a biblioteca".into(),
        ..Default::default()
    };
    thread::spawn(move || {
        // o automático não reclama todo intervalo de uma Steam que nunca foi configurada
        let steam = !auto || crate::var("STEAM_API_KEY").is_ok();
        let stores = Store::ALL
            .into_iter()
            .filter(|s| only.map_or((*s == Store::Steam && steam) || crate::connected(*s), |o| o == *s));
        let (mut summary, mut failed) = (Vec::new(), 0);
        for store in stores {
            let report = |p: Progress| {
                let status = {
                    let mut s = lock(&STATUS);
                    s.store = Some(store.slug().into());
                    s.label = p.label;
                    // total 0 é um aviso: mantém a contagem anterior
                    if p.total > 0 {
                        (s.current, s.total) = (p.current, p.total);
                    }
                    s.clone()
                };
                emit(Event::Progress(status));
            };
            {
                let mut s = lock(&STATUS);
                (s.current, s.total) = (0, 0);
            }
            report(Progress::step(0, 0, "buscando a biblioteca"));
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::sync(store, !auto, &report)))
                .unwrap_or_else(|_| Err("o sync parou por um erro interno".into()));
            match result {
                Ok(message) => {
                    lock(&ERRORS)[index(store)] = None;
                    failed += message.failed;
                    summary.push(format!("{}: {}", store.label(), message.text));
                }
                Err(message) => {
                    let error = classify(message);
                    summary.push(format!("{}: {error}", store.label()));
                    lock(&ERRORS)[index(store)] = Some(error);
                    let world = World::real();
                    emit(Event::Error(account(&world, store, &world.cache(store))));
                }
            }
        }
        // o estado final é escrito antes de soltar o lock, para um sync novo não ser sobrescrito
        let status = {
            let mut s = lock(&STATUS);
            s.running = false;
            s.store = None;
            s.label = summary.join(" ");
            s.failed = failed;
            s.clone()
        };
        drop(busy);
        emit(Event::Done(status));
    });
    Ok(())
}

/// HTTP 4xx (menos 429) no login = a loja recusou o código.
fn login_error(message: String) -> Error {
    let status = message.split_once("HTTP ").and_then(|(_, rest)| rest.get(..3)?.parse::<u16>().ok());
    let mut error = classify(message);
    if status.is_some_and(|s| (400..500).contains(&s) && s != 429) {
        error.code = Code::Auth;
    }
    error
}

/// Bloqueia na rede: a janela deve chamar fora da thread principal.
pub fn login_submit(slug: &str, text: &str) -> Result<Account, Error> {
    let store = store(slug)?;
    if store == Store::Steam {
        return Err(invalid("a Steam usa o .env"));
    }
    if crate::extract_code(text).is_none() {
        return Err(invalid("não achei o código no que foi colado"));
    }
    let _busy = Busy::acquire(crate::data_dir())?;
    let result = crate::login(store, text).map_err(login_error);
    lock(&ERRORS)[index(store)] = result.clone().err();
    result?;
    account_status(slug)
}

/// Monta a URL ou o arquivo a abrir; a interface nunca manda URL.
/// Dicas da comunidade para as conquistas de um jogo. Bloqueia na rede.
pub fn tips_get(key: &Key) -> Result<Vec<crate::tips::Tip>, Error> {
    let world = World::real();
    let data = world.data()?;
    let (store, _) = data.game(key)?;
    crate::tips::for_game(store.slug(), &key.id).map_err(|e| Error::new(Code::Network, e))
}

pub fn open_target(target: Value) -> Result<Opened, Error> {
    resolve(&World::real(), target)
}

fn resolve(world: &World, target: Value) -> Result<Opened, Error> {
    let target: Target = serde_json::from_value(target).map_err(|e| invalid(e.to_string()))?;
    match target {
        Target::Login { store: slug } => match store(&slug)? {
            Store::Gog => Ok(Opened::Url(crate::gog::LOGIN_URL.into())),
            Store::Epic => Ok(Opened::Url(crate::epic::LOGIN_URL.into())),
            Store::Steam => Err(invalid("a Steam usa o .env")),
        },
        Target::Tip { number } => Ok(Opened::Url(crate::tips::issue_url(number))),
        Target::NewTip { key, achievement } => {
            let data = world.data()?;
            let (store, game) = data.game(&key)?;
            let a = game.achievements.iter().flatten().find(|a| a.id == achievement);
            let a = a.ok_or_else(|| not_found("conquista não está no cache"))?;
            let title = format!("{}: {}", game.name, name_of(a));
            Ok(Opened::Url(crate::tips::new_url(store.slug(), &key.id, &a.id, &title)))
        }
        Target::Env {} => {
            let path = world.dir.join(".env");
            if !path.is_file() {
                return Err(not_found(format!("crie o arquivo .env em {}", world.dir.display())));
            }
            Ok(Opened::File(path))
        }
        Target::GameGuides { key } => {
            let data = world.data()?;
            let (store, game) = data.game(&key)?;
            let appid = data.steam_appid(store, &key.id, &game.name);
            let appid = appid.ok_or_else(|| not_found("este jogo não tem guias na Steam"))?;
            Ok(Opened::Url(format!("https://steamcommunity.com/app/{appid}/guides/?requiredtags%5B%5D=Achievements")))
        }
        Target::Guide { key, achievement, site } => {
            let data = world.data()?;
            let (store, game) = data.game(&key)?;
            let a = game.achievements.iter().flatten().find(|a| a.id == achievement);
            let a = a.ok_or_else(|| not_found("conquista não está no cache"))?;
            let term = if a.english.is_empty() { name_of(a) } else { a.english.clone() };
            match site {
                Site::Web => Ok(Opened::Url(crate::web_url(&game.name, &term))),
                Site::Steam => {
                    let appid = data.steam_appid(store, &key.id, &game.name);
                    let appid = appid.ok_or_else(|| not_found("este jogo não tem guias na Steam"))?;
                    Ok(Opened::Url(crate::guide_url(appid, &term)))
                }
            }
        }
    }
}

/// Diz se há capa em covers/; baixa só a de jogos em "Jogando agora". Bloqueia na rede.
pub fn cover_fetch(key: &Key) -> Result<bool, Error> {
    fetch_cover(&World::real(), key)
}

fn fetch_cover(world: &World, key: &Key) -> Result<bool, Error> {
    let store = world.data()?.game(key)?.0;
    let path = world.dir.join("covers").join(cover_name(key));
    if path.is_file() {
        return Ok(true);
    }
    Ok(library(world)?.playing_now.contains(key) && crate::cover::fetch(store, &key.id, &path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        collections::{BTreeMap, BTreeSet},
        fs,
    };

    const NOW: u64 = 1_800_000_000;

    fn world(test: &str) -> World {
        let dir = std::env::temp_dir().join(format!("tracker-view-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cache = json!({
            "1": {"name": "Alfa", "playtime_min": 0, "achievements": [
                {"apiname": "A", "achieved": 0, "name": "a", "rarity": 50.0},
                {"apiname": "B", "achieved": 0, "name": "b", "rarity": 2.0, "english": "Bee"}]},
            "2": {"name": "Beta", "playtime_min": 60, "last_played": NOW - 100, "achievements": [
                {"apiname": "A", "achieved": 1, "unlocked_at": NOW - 200, "rarity": 9.0},
                {"apiname": "B", "achieved": 0, "rarity": 40.0}]},
            "3": {"name": "Gama", "achievements": [{"apiname": "A", "achieved": 0, "rarity": 80.0}]},
            "4": {"name": "Delta", "playtime_min": 5, "achievements": [{"apiname": "A", "achieved": 1}]},
            "5": {"name": "Eco", "achievements": []},
            "6": {"name": "Foxtrot", "achievements": null, "synced_at": 7}
        });
        fs::write(dir.join("tracker.json"), cache.to_string()).unwrap();
        fs::write(dir.join("gog.json"), r#"{"9":{"name":"BETA™","achievements":[{"apiname":"X","achieved":0}]}}"#)
            .unwrap();
        World { dir, now: NOW, connected: [true, false, false] }
    }

    fn key(id: &str) -> Key {
        Key { store: "steam".into(), id: id.into() }
    }

    fn ids(keys: &[Key]) -> Vec<&str> {
        keys.iter().map(|k| k.id.as_str()).collect()
    }

    fn row<'a>(lib: &'a Library, id: &str) -> &'a GameRow {
        lib.games.iter().find(|g| g.key.id == id).unwrap()
    }

    #[test]
    fn played_states_and_orders() {
        let w = world("rules");
        let lib = library(&w).unwrap();
        for (id, played) in [("1", "no"), ("2", "yes"), ("3", "unknown"), ("4", "yes")] {
            assert_eq!(row(&lib, id).played, played, "{id}");
        }
        assert_eq!(row(&lib, "5").state, "no_achievements");
        assert_eq!(row(&lib, "6").state, "no_data");
        assert_eq!(row(&lib, "2").last_activity, Some(NOW - 100));
        assert_eq!(row(&lib, "1").hardest_left.as_ref().unwrap().id, "B");
        assert_eq!(ids(&lib.playing_now), ["2"]);
        // "1" não foi jogado; "3" e "9" faltam 1; "2" falta 1 e a que falta é mais rara que a de "3"
        assert_eq!(ids(&lib.closest), ["3", "2", "9"]);
        assert_eq!(lib.games.last().unwrap().key.id, "6");
        assert_eq!(lib.accounts[0].last_sync, Some(7));

        // fixado vem primeiro e marcação manual vale mais que os dados
        set_game(&w, &key("1"), &json!({"playing": true, "played": "yes"})).unwrap();
        let lib = library(&w).unwrap();
        assert_eq!(ids(&lib.playing_now), ["1", "2"]);
        assert_eq!(row(&lib, "1").played, "yes");
        set_game(&w, &key("1"), &json!({"hidden": true})).unwrap();
        assert_eq!(ids(&library(&w).unwrap().playing_now), ["2"]);
        // terminado há pouco só aparece se fixado
        let done = json!({"7": {"name": "Zulu", "last_played": NOW - 10,
            "achievements": [{"apiname": "A", "achieved": 1}]}});
        let before = fs::read_to_string(w.dir.join("gog.json")).unwrap();
        fs::write(w.dir.join("gog.json"), done.to_string()).unwrap();
        assert_eq!(ids(&library(&w).unwrap().playing_now), ["2"]);
        let zulu = Key { store: "gog".into(), id: "7".into() };
        set_game(&w, &zulu, &json!({"playing": true})).unwrap();
        assert_eq!(ids(&library(&w).unwrap().playing_now), ["7", "2"]);
        fs::write(w.dir.join("gog.json"), before).unwrap();

        set_view(&w, &json!({"sort": "missing_desc"})).unwrap();
        let lib = library(&w).unwrap();
        assert_eq!(lib.games[0].key.id, "1");
        assert_eq!(lib.games.last().unwrap().state, "no_data", "sem valor fica no fim");
        for bad in [json!({"sort": "x_asc"}), json!({"store": "xbox"}), json!({"nada": 1}), json!(3)] {
            assert_eq!(set_view(&w, &bad).unwrap_err().code, Code::Invalid, "{bad}");
        }
        assert_eq!(library(&w).unwrap().view.sort, "missing_desc");
    }

    #[test]
    fn prefs_merge_and_tracking() {
        let w = world("prefs");
        set_game(&w, &key("2"), &json!({"note": "n", "played": "no"})).unwrap();
        let first = set_achievement(&w, &key("2"), "B", &json!({"tracked": true, "note": "guia"})).unwrap();
        let second = set_achievement(&w, &key("2"), "A", &json!({"tracked": true})).unwrap();
        assert_eq!((first.order, second.order), (1, 2));
        // fixar não apaga nota, marcação nem rastreadas
        let pinned = set_game(&w, &key("2"), &json!({"playing": true})).unwrap();
        assert_eq!((pinned.pinned, pinned.played.as_str(), pinned.tracked), (true, "no", 1));
        let d = detail(&w, &key("2")).unwrap();
        assert_eq!(d.prefs.note, "n");
        // null explícito limpa
        assert_eq!(set_game(&w, &key("2"), &json!({"played": null})).unwrap().played, "yes");
        let lib = library(&w).unwrap();
        assert_eq!(lib.tracked.len(), 2);
        assert!(lib.tracked[1].achievement.done, "feita depois de rastrear continua listada");

        for bad in [json!({"played": "talvez"}), json!({"achievements": {}}), json!({"playing": 1})] {
            assert_eq!(set_game(&w, &key("2"), &bad).unwrap_err().code, Code::Invalid, "{bad}");
        }
        for (k, code) in [(key("../x"), Code::NotFound), (Key { store: "x".into(), id: "2".into() }, Code::Invalid)] {
            assert_eq!(set_game(&w, &k, &json!({})).unwrap_err().code, code);
        }
        assert_eq!(set_achievement(&w, &key("2"), "Z", &json!({})).unwrap_err().code, Code::NotFound);
        // fora de "Jogando agora" não baixa capa
        assert_eq!(fetch_cover(&w, &key("3")), Ok(false));
        assert!(!w.dir.join("covers").exists());
    }

    #[test]
    fn manual_list_fills_only_empty_games() {
        let w = world("manual");
        prefs::update(&w.prefs_path(), |p| {
            for id in ["5", "2"] {
                let a = crate::Achievement { id: "M".into(), ..Default::default() };
                let entry = p.entry_mut("steam", id);
                (entry.steam_appid, entry.manual) = (Some(391220), vec![a]);
            }
            Ok(())
        })
        .unwrap();
        assert!(set_achievement(&w, &key("5"), "M", &json!({"done": true})).unwrap().done);
        let d = detail(&w, &key("5")).unwrap();
        assert_eq!((d.manual, d.game.done, d.game.total), (true, 1, 1));
        let real = detail(&w, &key("2")).unwrap();
        assert_eq!((real.manual, real.game.total), (false, 2), "a lista da loja vence");
    }

    #[test]
    fn prefs_busy_while_another_process_writes() {
        let w = world("prefs-lock");
        let held = crate::lock_file(&w.dir.join("prefs.lock")).unwrap();
        assert_eq!(set_view(&w, &json!({"hide_done": false})).unwrap_err().code, Code::Busy);
        assert!(!w.prefs_path().exists());
        drop(held);
        assert!(set_view(&w, &json!({"hide_done": false})).is_ok());
    }

    #[test]
    fn corrupt_prefs_block_writes() {
        let w = world("corrupt");
        let path = w.prefs_path();
        for bad in ["{lixo", "", r#"{"version":2}"#] {
            fs::write(&path, bad).unwrap();
            assert_eq!(library(&w).unwrap_err().code, Code::Corrupt);
            assert_eq!(set_view(&w, &json!({"hide_done": false})).unwrap_err().code, Code::Corrupt);
            assert_eq!(set_game(&w, &key("2"), &json!({"playing": true})).unwrap_err().code, Code::Corrupt);
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
    }

    #[test]
    fn orphan_pins_survive_and_bad_cache_is_local() {
        let w = world("orphan");
        fs::write(
            w.prefs_path(),
            r#"{"version":1,"games":{"steam":{"404":{"playing":true,"achievements":{"A":{"tracked":true}}}}}}"#,
        )
        .unwrap();
        fs::write(w.dir.join("epic.json"), "lixo").unwrap();
        set_view(&w, &json!({"hide_done": false})).unwrap();
        let lib = library(&w).unwrap();
        assert!(lib.playing_now.iter().all(|k| k.id != "404") && lib.tracked.is_empty());
        assert_eq!(lib.accounts[2].error.as_ref().unwrap().code, Code::Corrupt);
        assert!(prefs::load(&w.prefs_path()).unwrap().entry("steam", "404").unwrap().game.playing);
    }

    #[test]
    fn targets_and_errors() {
        let w = world("targets");
        let open = |v: Value| resolve(&w, v);
        let guide = |store: &str, id: &str, a: &str, site: &str| {
            open(json!({"kind": "guide", "key": {"store": store, "id": id}, "achievement": a, "site": site}))
        };
        assert_eq!(guide("steam", "1", "B", "steam").unwrap(), Opened::Url(crate::guide_url(1, "Bee")));
        assert_eq!(guide("steam", "1", "A", "web").unwrap(), Opened::Url(crate::web_url("Alfa", "a")));
        // GOG usa o appid do jogo de mesmo título na Steam
        assert_eq!(guide("gog", "9", "X", "steam").unwrap(), Opened::Url(crate::guide_url(2, "X")));
        assert_eq!(open(json!({"kind": "login", "store": "steam"})).unwrap_err().code, Code::Invalid);
        assert_eq!(open(json!({"kind": "env"})).unwrap_err().code, Code::NotFound);
        assert_eq!(open(json!({"kind": "url", "url": "https://x"})).unwrap_err().code, Code::Invalid);

        for (message, code) in [
            ("falha de rede em h: Io (se persistir, entre de novo na GOG)", Code::Network),
            ("preencha STEAM_ID no arquivo .env", Code::Auth),
            ("GOG: faça o login primeiro", Code::Auth),
            ("x.json corrompido: y", Code::Corrupt),
            ("GetOwnedGames: HTTP 503 (confira STEAM_API_KEY e STEAM_ID)", Code::Network),
            ("h respondeu HTTP 429 (se persistir, entre de novo na Epic)", Code::Network),
        ] {
            assert_eq!(classify(message.into()).code, code, "{message}");
        }
        let busy = Busy::acquire(&w.dir).unwrap();
        assert_eq!(Busy::acquire(&w.dir).err().unwrap().code, Code::Busy);
        drop(busy);
        assert!(Busy::acquire(&w.dir).is_ok());

        for (message, code) in [
            ("auth.gog.com respondeu HTTP 400", Code::Auth),
            ("h respondeu HTTP 429", Code::Network),
            ("h respondeu HTTP 503", Code::Network),
            ("h respondeu algo que não é JSON", Code::Network),
            ("falha de rede em h: Io", Code::Network),
        ] {
            assert_eq!(login_error(message.into()).code, code, "{message}");
        }
    }

    #[test]
    fn fixture_matches_contract() {
        #[derive(Serialize, Deserialize)]
        struct Fixture {
            _note: String,
            library: Library,
            details: BTreeMap<String, GameDetail>,
            sync_status: SyncStatus,
        }
        let text = include_str!("../dev/fixture.json");
        let fixture: Fixture = serde_json::from_str(text).unwrap();
        // ida e volta igual = nenhum campo sobrando, faltando ou com outro nome
        assert_eq!(serde_json::to_value(&fixture).unwrap(), serde_json::from_str::<Value>(text).unwrap());

        let lib = &fixture.library;
        check_view(&lib.view).unwrap();
        assert_eq!(fixture.details.len(), lib.games.len());
        for game in &lib.games {
            let d = &fixture.details[&format!("{}:{}", game.key.store, game.key.id)];
            assert_eq!(&d.game, game);
            assert_eq!(game.total, d.achievements.len());
            assert_eq!(game.done, d.achievements.iter().filter(|a| a.done).count());
            assert_eq!(game.tracked, d.achievements.iter().filter(|a| a.tracked && !a.done).count());
            for a in d.achievements.iter().filter(|a| a.tracked) {
                assert!(lib.tracked.iter().any(|t| t.key == game.key && &t.achievement == a));
            }
        }
        // os casos que as telas precisam desenhar
        let states: BTreeSet<&str> = lib.games.iter().map(|g| g.state.as_str()).collect();
        let played: BTreeSet<&str> = lib.games.iter().map(|g| g.played.as_str()).collect();
        assert_eq!((states.len(), played.len()), (3, 3));
        assert!(lib.games.iter().any(|g| g.pinned) && lib.games.iter().any(|g| g.playing && !g.pinned));
        assert!(lib.games.iter().any(|g| g.total > 0 && g.done == g.total));
        assert!(
            lib.tracked.iter().any(|t| t.achievement.done)
                && lib.tracked.iter().any(|t| !t.achievement.note.is_empty())
        );
        assert!(fixture.details.values().flat_map(|d| &d.achievements).any(|a| a.hidden && a.description.is_empty()));
        assert!(lib.accounts.iter().any(|a| a.error.is_some()));
    }
}
