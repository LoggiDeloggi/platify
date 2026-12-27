// Sobreposição em jogo (Shift+F7): o que falta no jogo aberto, com a descrição.
import { call, listen } from './api.js';
import { el, tipsBlock, fmtRarity, errorFull, keyId, STORES } from './ui.js';

const select = document.getElementById('jogo');
const summary = document.getElementById('resumo');
const list = document.getElementById('lista');
const showDone = document.getElementById('feitas');
const PICK = 'overlay-game';

let games = new Map();

function item(a, tips) {
  return el('li', { class: a.done ? 'ov-done' : '' },
    el('p', { class: 'ov-name', text: a.name }),
    el('p', { text: a.description || 'A loja não informa a descrição.' }),
    el('p', { class: 'muted', text: [a.done && 'Feita', a.tracked && !a.done && 'Rastreada',
      a.rarity !== null && `${fmtRarity(a.rarity)} dos jogadores`].filter(Boolean).join(', ') }),
    a.note && el('p', { class: 'muted', text: a.note }),
    tipsBlock(tips.filter((t) => t.achievement === a.id), false));
}

async function show() {
  const game = games.get(select.value);
  if (!game) return;
  const { achievements } = await call('game_get', { key: game.key });
  const left = achievements.filter((a) => !a.done);
  // as rastreadas primeiro; o resto na ordem escolhida no app
  const shown = [...(showDone.checked ? achievements : left)].sort((a, b) => (b.tracked && !b.done) - (a.tracked && !a.done));
  summary.textContent = left.length ? `Faltam ${left.length} de ${achievements.length}` : 'Tudo feito';
  const draw = (tips) => list.replaceChildren(...shown.map((a) => item(a, tips)));
  draw([]);
  // as dicas chegam depois; trocar de jogo no meio do caminho descarta as antigas
  call('tips_get', { key: game.key }).then((tips) => { if (games.get(select.value) === game) draw(tips); }).catch(() => {});
}

async function load() {
  try {
    const [library, running] = await Promise.all([call('library_get'), call('running_game')]);
    document.getElementById('atalho').textContent = library.view.hotkey;
    const playable = library.games.filter((g) => g.state === 'ok');
    games = new Map(playable.map((g) => [keyId(g.key), g]));
    const now = library.playing_now.map(keyId).filter((id) => games.has(id));
    const option = (id) => el('option', { value: id, text: `${games.get(id).name} (${STORES[games.get(id).key.store]})` });
    const rest = [...games.keys()].filter((id) => !now.includes(id))
      .sort((a, b) => games.get(a).name.localeCompare(games.get(b).name, 'pt-BR', { numeric: true }));
    select.replaceChildren(
      el('optgroup', { label: 'Jogando agora' }, now.map(option)),
      el('optgroup', { label: 'Todos' }, rest.map(option)));
    // jogo aberto na Steam, senão a última escolha, senão o primeiro de "Jogando agora"
    const wanted = [running && keyId(running), localStorage.getItem(PICK), now[0], rest[0]].find((id) => games.has(id));
    if (!wanted) {
      summary.textContent = 'Nenhum jogo com conquistas. Sincronize no app.';
      list.replaceChildren();
      return;
    }
    select.value = wanted;
    await show();
  } catch (e) {
    summary.textContent = errorFull(e);
    list.replaceChildren();
  }
}

select.addEventListener('change', () => { localStorage.setItem(PICK, select.value); show(); });
showDone.addEventListener('change', show);
document.getElementById('fechar').addEventListener('click', () => call('overlay_hide'));
document.addEventListener('keydown', (e) => { if (e.key === 'Escape') call('overlay_hide'); });

listen('overlay:show', () => { load(); list.focus(); });
listen('sync:done', load);
load();
