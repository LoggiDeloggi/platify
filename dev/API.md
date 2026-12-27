# Contrato janela ⇄ Rust (congelado)

A interface fala só com o que está aqui e desenha contra `dev/fixture.json`
(`{_note, library: Library, details: {"<store>:<id>": GameDetail}, sync_status: SyncStatus}`, dados falsos).
Tipos e regras: `src/view.rs`.

```js
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
await invoke('game_get', { key: { store: 'steam', id: '620' } });
```

## Básico

- `Key = {store: "steam"|"gog"|"epic", id: string}`.
- Comando que falha rejeita com `Error = {code, message}`; `code`: `auth | network | busy | corrupt | not_found | invalid`.
  `corrupt` = `prefs.json` (ou o cache da loja pedida) ilegível; nada é gravado.
- Datas em segundos Unix. Campo sem valor vem como `null`, nunca omitido.
- Texto das lojas (nomes, descrições, notas) só por `textContent`.

## Comandos

### `library_get {}` → `Library`

```json
{
  "games": [ /* GameRow, todos, já na ordem de view.sort */ ],
  "playing_now": [ {"store": "steam", "id": "620"} ],
  "closest": [ {"store": "steam", "id": "1145"} ],
  "tracked": [ /* Tracked */ ],
  "accounts": [ /* Account, sempre as 3 lojas: steam, gog, epic */ ],
  "view": { /* View */ }
}
```

- **Filtros são da interface** (`games` vem completo, para contar os escondidos). Aplicar `view.store`,
  `view.unplayed` (esconde `played == "no"`; `"unknown"` vai para o grupo recolhido "Sem registro de tempo"),
  `view.completed` (`state == "ok" && done == total`), `view.no_achievements` (só `state == "no_achievements"`) e `hidden`.
  `no_data` (a busca de conquistas nunca deu certo) **continua visível** como "sem dados": falha não vira lista vazia.
  Fixado (`pinned`) ignora os três filtros de "hide", mas não `hidden`.
- `playing_now`: "Jogando agora" pronto: fixados primeiro, depois os incompletos (`state == "ok"`) com atividade
  nos últimos 14 dias; sem ocultos.
- `closest`: "Mais perto da platina" pronto e completo (a Caçada vazia mostra os 5 primeiros). Só incompletos,
  não ocultos e `played != "no"`; menos faltando primeiro, desempate pela que falta ser menos rara.
- `tracked`: todas as rastreadas, ordenadas por nome do jogo e `order`. `achievement.done == true` vai para
  "Concluídas". A "próxima rastreada" de um jogo é a primeira dele com `done == false`.

### `GameRow`

```json
{
  "key": {"store": "steam", "id": "620"}, "name": "Farol de Sal",
  "done": 3, "total": 7, "state": "ok", "played": "yes",
  "playing": true, "pinned": true, "hidden": false,
  "playtime_min": 1265, "last_activity": 1798213600,
  "hardest_left": {"id": "STORM", "name": "Olho da tempestade", "rarity": 1.9},
  "tracked": 2, "has_cover": false
}
```

- `state`: `ok | no_achievements | no_data` (nos dois últimos, `done = total = 0`).
- `played`: `yes | no | unknown` (marcação manual, senão o que a loja informou).
- `pinned` = fixado pelo usuário (`prefs.playing`); `playing` = fixado ou ativo há até 14 dias.
- `hardest_left`: a que falta com menor raridade, ou `null`. `rarity` é % de jogadores (menor = mais rara).
- `tracked`: quantas rastreadas ainda faltam. "Faltam" = `total - done`.
- `has_cover`: a capa está em `http://cover.localhost/<store>-<id>.jpg` (no `id`, tudo que não for letra ASCII,
  dígito ou `-` vira `_`).

### `Achievement` e `Tracked`

```json
{
  "id": "NO_LAMP", "name": "Às escuras", "description": "Termine a ilha norte sem usar a lanterna.",
  "hidden": false, "done": false, "unlocked_at": null, "rarity": 4.8,
  "tracked": true, "order": 2, "note": "Salvar antes da caverna; a chave fica atrás da boia."
}
```

`Tracked = {key, name /* do jogo */, steam_guides: bool, achievement: Achievement}`.
Secreta sem texto (`hidden` e `description == ""`; `name` pode ser só o id): "A loja não informa a descrição".
`rarity` e `unlocked_at` podem ser `null`.

### `game_get {key}` → `GameDetail`

```json
{
  "game": { /* GameRow */ },
  "prefs": {"playing": true, "hidden": false, "played": null, "note": ""},
  "achievements": [ /* Achievement, todas, já na ordem de view.ach_sort */ ],
  "steam_guides": true
}
```

"Esconder feitas" (`view.hide_done`) é da interface. `steam_guides: false` = não oferecer guia na Steam.
Nunca usa a rede.

### `game_prefs_set {key, prefs}` → `GameRow`

`prefs`: **qualquer subconjunto** de `{playing: bool, hidden: bool, played: "yes"|"no"|null, note: string}`.
Campo ausente é mantido; `played: null` limpa a marcação. Rastreadas nunca são afetadas.
Desfazer: reenviar os valores anteriores.

```js
await invoke('game_prefs_set', { key, prefs: { playing: true } });
// → {"key": {...}, "name": "Farol de Sal", ..., "pinned": true}
```

Depois de gravar, chame `library_get` se precisar de `playing_now`/`closest`/ordem atualizados.

### `steam_list_attach {key}` → `null`

Só GOG e Epic, em jogo sem conquistas na própria loja: traz a lista da Steam de mesmo título. Depois, `GameDetail.manual` é `true` e `achievement_prefs_set` aceita `{done}`.

### `achievement_prefs_set {key, achievement, prefs}` → `Achievement`

`achievement` é o `id`; `prefs`: subconjunto de `{tracked: bool, order: inteiro >= 0, note: string}`.
Ao passar a rastrear sem `order`, vai para o fim da lista do jogo. Reordenar = gravar o `order` das afetadas.

```js
await invoke('achievement_prefs_set', { key, achievement: 'LOGBOOK', prefs: { tracked: true } });
// → {"id": "LOGBOOK", ..., "tracked": true, "order": 3, "note": ""}
```

### `view_set {view}` → `View`

`view`: subconjunto de `View`; devolve a `View` inteira. Depois, `library_get`/`game_get` para a nova ordem.

```json
{"store": "all", "unplayed": "hide", "completed": "hide", "no_achievements": "hide",
 "sort": "closest", "hide_done": true, "ach_sort": "rarity_desc"}
```

| campo | valores (o primeiro é o padrão) |
|---|---|
| `store` | `all`, `steam`, `gog`, `epic` |
| `unplayed`, `completed`, `no_achievements` | `hide`, `show` |
| `sort` | `closest`, ou `<coluna>_asc` / `<coluna>_desc` |
| `hide_done` | `true`, `false` |
| `ach_sort` | `rarity_desc` (**comuns primeiro**), `rarity_asc` (raras primeiro), `name_asc`, `name_desc`, `date_desc`, `date_asc` |

Colunas de `sort`: `name` (Jogo), `store` (Loja), `progress` (Progresso, fração feita), `missing` (Faltam),
`hardest` (Mais difícil, raridade: `asc` = mais rara primeiro), `playtime` (Tempo), `activity` (Última atividade),
`pinned` (Fixar, `desc` = fixados primeiro). Valor vazio fica sempre no fim.

### `sync_start {store}` → `null`

`store`: uma loja, ou `null` (Steam e as que têm login). Volta na hora; acompanhe pelos eventos.
Rejeita com `busy` se já houver sync ou login, também em outro processo (`sync.lock` na pasta de dados;
as preferências usam `prefs.lock`, então fixar e anotar seguem valendo durante o sync).

### `sync_status {}` → `SyncStatus`

```json
{"running": true, "store": "steam", "current": 3, "total": 6, "label": "Farol de Sal", "failed": 0}
```

`failed` (só no `sync:done`): jogos que ficaram sem atualizar nas lojas que terminaram bem.
`total == 0`: sem contagem, mostre só `label`. Chame ao abrir a tela (um sync pode já estar rodando).

### `login_submit {store, text}` → `Account`

`store`: `gog` ou `epic`; `text`: o que foi colado (URL, JSON ou código). Espera a rede (mostre carregando).
Erros: `invalid`, `busy`, `auth`, `network`.

```json
{"store": "gog", "connected": true, "last_sync": 1798213600, "error": null}
```

`last_sync: null` = sem registro (cache antigo), não "nunca sincronizado".

`Account.error` é `Error | null`: o último erro de sync/login desde que o app abriu, ou `corrupt` se o
cache da loja está ilegível. Ação sugerida: `auth` na Steam → "Abrir .env"; `auth` em GOG/Epic → "Abrir login".

### `open_target {target}` → `null`

A interface nunca manda URL.

```json
{"kind": "login", "store": "gog"}
{"kind": "env"}
{"kind": "game_guides", "key": {"store": "steam", "id": "620"}}
{"kind": "guide", "key": {"store": "steam", "id": "620"}, "achievement": "NO_LAMP", "site": "steam"}
```

`site`: `steam` (guia na Steam; `not_found` sem `steam_guides`) ou `web` (busca, sempre disponível).

```js
await invoke('open_target', { target: { kind: 'env' } });
```

### `cover_fetch {key}` → `boolean`

`true` se a capa existe. Só baixa para jogos em `playing_now` (Steam pelo appid; GOG e Epic pelo catálogo
público; só HTTPS, até 2 MB, JPEG/PNG/WebP). Espera a rede; falha devolve `false`.

```json
false
```

## Eventos

| evento | payload | quando |
|---|---|---|
| `sync:progress` | `SyncStatus` (`running: true`, `store` da vez) | a cada jogo ou aviso |
| `sync:error` | `Account` (com `error`) | uma loja falhou; as outras continuam |
| `sync:done` | `SyncStatus` (`running: false`, `store: null`, `label` = resumo de todas) | uma vez, no fim; chame `library_get` |

```js
await listen('sync:done', ({ payload }) => payload.label);
// {"running": false, "store": null, "current": 6, "total": 6, "label": "Steam: 6 jogos: ...", "failed": 0}
```

## Para a casca (`src/bin/app.rs`)

Cada comando é `platify::view::<mesmo nome>`, com os argumentos acima (`prefs`, `view`, `target` como
`serde_json::Value`, para erro de formato virar `{code: "invalid"}`):

- `library_get()`, `game_get(&key)`, `game_prefs_set(&key, &prefs)`, `achievement_prefs_set(&key, &achievement, &prefs)`
- `view_set(&view)`, `sync_status()`, `cover_fetch(&key)`
- `sync_start(store.as_deref(), move |e| { let _ = app.emit(e.name(), &e); })`
- `login_submit(&store, &text)`: bloqueia; use comando `async`.
- `open_target(target)` devolve `Opened::Url(String) | Opened::File(PathBuf)`; a casca abre com o `opener`.
- Protocolo `cover`: servir só arquivos de `data_dir()/covers` cujo nome tenha letras, dígitos, `-`, `_` e `.jpg`.

## Sync automático

`View.auto_minutes` (padrão 30, 0 desliga). O app dispara os mesmos eventos `sync:*`, buscando só o que pode ter mudado.

## Dicas

`tips_get {key}` → `Tip[] {number, store, game, achievement, text, author, up, down, troll}`, já ordenadas. Alvos de `open_target`: `{kind: "new_tip", key, achievement}` e `{kind: "tip", number}`.
