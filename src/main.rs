//! CLI. A lógica fica em lib.rs.

use platify::*;

/// Sem argumento sincroniza a Steam e as lojas em que há login.
fn sync_cli(only: Option<Store>) -> Res<()> {
    let stores = Store::ALL.into_iter().filter(|s| only.map_or(*s == Store::Steam || connected(*s), |o| o == *s));
    let _lock = lock_file(&data_dir().join(SYNC_LOCK)).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock => "já há um sync ou login em andamento".to_string(),
        _ => format!("não consegui gravar {SYNC_LOCK}: {e}"),
    })?;
    let mut errors = Vec::new();
    for store in stores {
        match sync(store, true, &|m| eprintln!("{m}")) {
            Ok(m) => println!("{}: {}", store.label(), m.text),
            Err(e) => errors.push(format!("{}: {e}", store.label())),
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

fn list() -> Res<()> {
    let rows = rows()?;
    if rows.is_empty() {
        return Err("sem dados: rode 'sync' primeiro".into());
    }
    for (p, store, id, name) in &rows {
        println!("{:>5.1}%  {:>4}/{:<4} {:<5} {id}  {name}", percent(*p), p.0, p.1, store.slug());
    }
    let (done, total) = rows.iter().fold((0, 0), |acc, r| (acc.0 + r.0.0, acc.1 + r.0.1));
    let complete = rows.iter().filter(|r| r.0.0 == r.0.1).count();
    println!("\n{} jogos com conquistas, {complete} em 100%.", rows.len());
    println!("Total desbloqueado: {done}/{total} ({:.1}%)", percent((done, total)));
    Ok(())
}

fn show(store: Store, id: &str) -> Res<()> {
    let cache = load(store)?;
    let game = cache.get(id).ok_or("jogo não está no cache (veja os ids em 'list')")?;
    let Some(p) = progress(game) else {
        return Err(format!("{}: sem conquistas ou sem dados", game.name));
    };
    let terms = search_terms(store, id, game).unwrap_or_default();
    let appid = steam_appid(store, id, &game.name);

    println!("{} — {}/{} ({:.1}%)", game.name, p.0, p.1, percent(p));
    let mut list: Vec<_> = game.achievements.iter().flatten().collect();
    list.sort_by_key(|a| a.achieved);
    for a in list {
        let mark = if a.achieved == 1 { "x" } else { " " };
        let name = if a.name.is_empty() { &a.id } else { &a.name };
        println!("[{mark}] {name}");
        if !a.description.is_empty() {
            println!("    {}", a.description);
        }
        if a.achieved != 1 {
            let term = terms.get(&a.id).unwrap_or(name);
            if let Some(appid) = appid {
                println!("    Steam: {}", guide_url(appid, term));
            }
            println!("    Web:   {}", web_url(&game.name, term));
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = |s| Store::parse(s).ok_or("loja: steam, gog ou epic".to_string());
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["sync"] => sync_cli(None),
        ["sync", s] => store(s).and_then(|s| sync_cli(Some(s))),
        ["list"] => list(),
        ["show", id] => show(Store::Steam, id),
        ["show", s, id] => store(s).and_then(|s| show(s, id)),
        _ => Err("uso: platify [sync [loja] | list | show [loja] <id>]".into()),
    };
    if let Err(e) = result {
        eprintln!("erro: {e}");
        std::process::exit(1);
    }
}
