//! `prefs.json`: as escolhas do usuário. O sync nunca escreve aqui.

use crate::view::{Code, Error};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path, sync::Mutex, thread, time::Duration};

pub const FILE: &str = "prefs.json";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct View {
    pub store: String,
    pub unplayed: String,
    pub completed: String,
    pub no_achievements: String,
    pub sort: String,
    pub hide_done: bool,
    pub ach_sort: String,
    /// Intervalo do sync automático em minutos; 0 desliga.
    pub auto_minutes: u32,
    /// Atalho global da sobreposição, ex.: "Shift+F7".
    pub hotkey: String,
}

impl Default for View {
    fn default() -> Self {
        View {
            store: "all".into(),
            unplayed: "hide".into(),
            completed: "hide".into(),
            no_achievements: "hide".into(),
            sort: "closest".into(),
            hide_done: true,
            ach_sort: "rarity_desc".into(),
            auto_minutes: 30,
            hotkey: "Shift+F7".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct GamePrefs {
    pub playing: bool,
    pub hidden: bool,
    /// Marcação manual: "yes", "no" ou null.
    pub played: Option<String>,
    pub note: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct AchievementPrefs {
    pub tracked: bool,
    pub order: u32,
    pub note: String,
    /// Feita, só para as listas marcadas à mão.
    pub done: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Entry {
    #[serde(flatten)]
    pub game: GamePrefs,
    pub achievements: BTreeMap<String, AchievementPrefs>,
    /// Jogo da Steam de onde veio a lista manual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_appid: Option<u32>,
    /// Lista emprestada da Steam para um jogo cuja loja não envia conquistas. O sync não mexe aqui.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub manual: Vec<crate::Achievement>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Prefs {
    pub version: u32,
    #[serde(default)]
    pub view: View,
    /// loja -> id -> escolhas. Jogos que sumiram do cache continuam aqui.
    #[serde(default)]
    pub games: BTreeMap<String, BTreeMap<String, Entry>>,
}

impl Prefs {
    pub fn entry(&self, store: &str, id: &str) -> Option<&Entry> {
        self.games.get(store)?.get(id)
    }

    pub fn entry_mut(&mut self, store: &str, id: &str) -> &mut Entry {
        self.games.entry(store.into()).or_default().entry(id.into()).or_default()
    }
}

fn corrupt(message: String) -> Error {
    Error::new(Code::Corrupt, message)
}

/// Sem arquivo = padrões. Qualquer outro problema é erro, para nunca sobrescrever as escolhas.
pub fn load(path: &Path) -> Result<Prefs, Error> {
    let name = path.display();
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(Prefs { version: VERSION, view: View::default(), games: BTreeMap::new() });
        }
        Err(e) => return Err(corrupt(format!("não consegui ler {name}: {e}"))),
    };
    let prefs: Prefs = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| corrupt(format!("{name} corrompido: {e}")))?;
    if prefs.version != VERSION {
        return Err(corrupt(format!("{name}: versão {} desconhecida", prefs.version)));
    }
    Ok(prefs)
}

/// Separado do lock do sync: fixar um jogo ou salvar uma nota não espera o sync acabar.
const LOCK_FILE: &str = "prefs.lock";

/// A gravação é curta: espera até 1 s por outro processo antes de desistir.
fn lock_across(path: &Path) -> Result<fs::File, Error> {
    let mut tries = 0;
    loop {
        match crate::lock_file(path) {
            Ok(file) => return Ok(file),
            Err(e) if e.kind() != ErrorKind::WouldBlock => {
                return Err(corrupt(format!("não consegui gravar {}: {e}", path.display())));
            }
            Err(_) if tries == 20 => return Err(Error::new(Code::Busy, "outra janela está gravando as preferências")),
            Err(_) => {
                tries += 1;
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Lê, altera e grava sob um único lock. Se ler ou alterar falhar, nada é gravado.
pub fn update<T>(path: &Path, change: impl FnOnce(&mut Prefs) -> Result<T, Error>) -> Result<T, Error> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _other_processes = lock_across(&path.with_file_name(LOCK_FILE))?;
    let mut prefs = load(path)?;
    let result = change(&mut prefs)?;
    crate::write(path, &prefs).map_err(corrupt)?;
    Ok(result)
}
