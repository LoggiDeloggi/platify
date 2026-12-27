import { call } from './api.js';
import { el, button, act, app, cover, progress, missing, pinButton, achievementRow, achName, emptyState, kbdHint,
  keyId, sameKey, gameHref, fmtRarity, storeErrors, STORES } from './ui.js';

let doneOpen = false;

/* Uma tentativa por jogo e por sessão: sem isso, falha vira laço de redesenho. */
const coverTried = new Set();

async function fetchCovers(games) {
  const wanted = games.filter((g) => !g.has_cover && !coverTried.has(keyId(g.key)));
  for (const g of wanted) coverTried.add(keyId(g.key));
  let got = false;
  for (const g of wanted) {
    try { got = (await call('cover_fetch', { key: g.key })) || got; } catch { /* fica o espaço vazio */ }
  }
  if (got) app.refresh();
}

function huntRow(g, next) {
  const hardest = g.hardest_left;
  return el('li', { class: 'hunt', 'data-row': true, 'data-game': true },
    cover(g, 'cover-hunt'),
    el('div', { class: 'hunt-body' },
      el('p', { class: 'hunt-title' },
        el('a', { class: 'game-name', href: gameHref(g.key), text: g.name, 'data-main': true, 'data-fk': `open:${keyId(g.key)}` }),
        el('span', { class: 'muted', text: STORES[g.key.store] })),
      g.state === 'ok'
        ? el('p', { class: 'hunt-progress' }, progress(g), el('span', { class: 'figure muted', text: `${g.done} de ${g.total}` }))
        : null,
      hardest && el('p', { class: 'one-line' }, el('span', { class: 'muted', text: 'Mais difícil: ' }),
        `${hardest.name} (${fmtRarity(hardest.rarity)})`),
      next && el('p', { class: 'one-line' }, el('span', { class: 'muted', text: 'Próxima rastreada: ' }),
        achName(next.achievement))),
    missing(g),
    pinButton(g, `pin:${keyId(g.key)}`));
}

/* Reordenar: renumera as pendentes do jogo e grava uma a uma. */
function move(items, i, delta) {
  const order = [...items];
  [order[i], order[i + delta]] = [order[i + delta], order[i]];
  return act(async () => {
    for (const [n, t] of order.entries()) {
      if (t.achievement.order !== n + 1) {
        await call('achievement_prefs_set', { key: t.key, achievement: t.achievement.id, prefs: { order: n + 1 } });
      }
    }
  });
}

function trackedGroup(items, byId) {
  const { key, name, steam_guides } = items[0];
  const game = byId.get(keyId(key));
  return el('section', { class: 'group', 'data-game': true },
    el('h3', {},
      el('a', { class: 'game-name', href: gameHref(key), text: name, 'data-fk': `group:${keyId(key)}` }),
      el('span', { class: 'muted', text: game?.state === 'ok' ? `faltam ${game.total - game.done}` : STORES[key.store] })),
    el('ul', { class: 'ach-list' }, items.map((t, i) => achievementRow({
      key,
      a: t.achievement,
      steamGuides: steam_guides,
      extra: t.achievement.done || items.length < 2 ? [] : [
        button(null, {
          class: 'btn-icon', 'aria-label': `Subir ${achName(t.achievement)}`, title: 'Subir',
          disabled: i === 0, 'data-fk': `up:${keyId(key)}:${t.achievement.id}`,
          onclick: () => move(items, i, -1),
        }, 'up'),
        button(null, {
          class: 'btn-icon', 'aria-label': `Descer ${achName(t.achievement)}`, title: 'Descer',
          disabled: i === items.length - 1, 'data-fk': `down:${keyId(key)}:${t.achievement.id}`,
          onclick: () => move(items, i, 1),
        }, 'down'),
      ],
    }))));
}

const groupByGame = (items) => {
  const groups = new Map();
  for (const t of items) {
    const id = keyId(t.key);
    if (!groups.has(id)) groups.set(id, []);
    groups.get(id).push(t);
  }
  return [...groups.values()];
};

export async function cacada() {
  const lib = await call('library_get');
  const byId = new Map(lib.games.map((g) => [keyId(g.key), g]));
  const find = (keys) => keys.map((k) => byId.get(keyId(k))).filter(Boolean);
  const title = el('h1', { text: 'Caçada' });

  const errors = storeErrors(lib.accounts);
  if (!lib.games.length) {
    return [title, ...errors, errors.length ? null : emptyState('Sua biblioteca está vazia',
      'Conecte uma loja e sincronize para começar a caçar.',
      el('a', { class: 'btn btn-primary', href: '#/contas', text: 'Ir para Contas' }))].filter(Boolean);
  }

  const pending = lib.tracked.filter((t) => !t.achievement.done);
  const done = lib.tracked.filter((t) => t.achievement.done);
  const nextOf = (k) => pending.find((t) => sameKey(t.key, k)) ?? null;
  const playing = find(lib.playing_now);
  const out = [title, ...errors];
  fetchCovers(playing); // sem await: a tela não espera a rede

  if (playing.length) {
    out.push(el('section', { 'aria-labelledby': 'h-agora' },
      el('h2', { id: 'h-agora', text: 'Jogando agora' }),
      el('ul', { class: 'hunt-list' }, playing.map((g) => huntRow(g, nextOf(g.key))))));
  }

  if (!playing.length && !pending.length) {
    const closest = find(lib.closest).slice(0, 5);
    out.push(el('section', { 'aria-labelledby': 'h-perto' },
      el('h2', { id: 'h-perto', text: closest.length ? 'Mais perto da platina' : 'Nada em caçada' }),
      closest.length
        ? [el('p', { class: 'muted', text: 'Nada fixado ainda. Fixe um destes para acompanhar aqui.' }),
          el('ul', { class: 'hunt-list' }, closest.map((g) => huntRow(g)))]
        : emptyState('Sem sugestões no momento', 'Escolha um jogo na biblioteca e fixe.',
          el('a', { class: 'btn', href: '#/biblioteca', text: 'Abrir biblioteca' }))));
  }

  out.push(el('section', { 'aria-labelledby': 'h-rastreadas' },
    el('h2', { id: 'h-rastreadas', text: 'Conquistas rastreadas' }),
    pending.length
      ? groupByGame(pending).map((items) => trackedGroup(items, byId))
      : el('p', { class: 'muted', text: 'Nenhuma pendente. Abra um jogo e use "Rastrear" (T) nas conquistas que quer buscar.' })));

  if (done.length) {
    out.push(el('section', {},
      button(`Concluídas (${done.length})`, {
        class: 'disclosure', 'aria-expanded': String(doneOpen), 'data-hidedone': true, 'data-fk': 'done',
        onclick: () => { doneOpen = !doneOpen; app.refresh(); },
      }, doneOpen ? 'down' : 'right'),
      doneOpen && groupByGame(done).map((items) => trackedGroup(items, byId))));
  }

  out.push(kbdHint(['↑↓', 'navegar'], ['Enter', 'abrir'], ['F', 'fixar'], ['T', 'rastrear'], ['H', 'concluídas'], ['/', 'buscar']));
  return out;
}
