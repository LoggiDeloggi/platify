import { call } from './api.js';
import { el, icon, button, act, app, progress, missing, pinButton, setPlayed, setHidden, emptyState, kbdHint,
  keyId, gameHref, fmtRarity, fmtWhen, fmtPlaytime, storeErrors, STORES } from './ui.js';

const COLUMNS = [ // [chave do sort, rótulo, classe, direção no primeiro clique]
  ['name', 'Jogo', 'c-name', 'asc'],
  ['store', 'Loja', 'c-store', 'asc'],
  ['progress', 'Progresso', 'c-progress', 'desc'],
  ['missing', 'Faltam', 'c-missing', 'asc'],
  ['hardest', 'Mais difícil', 'c-hardest', 'asc'],
  ['playtime', 'Tempo', 'c-time', 'desc'],
  ['activity', 'Última atividade', 'c-activity', 'desc'],
  ['pinned', 'Fixar', 'c-pin', 'desc'],
];

let unknownOpen = false;
let hiddenOpen = false;

const setView = (view) => act(() => call('view_set', { view }));

function row(g, unknown = false) {
  const id = keyId(g.key);
  const h = g.hardest_left;
  return el('tr', { 'data-row': true, 'data-game': true },
    el('th', { scope: 'row', class: 'c-name' },
      el('a', { class: 'game-name', href: gameHref(g.key), text: g.name, title: g.name, 'data-main': true, 'data-fk': `open:${id}` })),
    el('td', { class: 'c-store muted', text: STORES[g.key.store] }),
    el('td', { class: 'c-progress' }, unknown
      ? button('Já joguei', { class: 'btn', 'data-fk': `played:${id}`, onclick: () => setPlayed(g, 'yes') })
      : g.state === 'ok' ? [progress(g), el('span', { class: 'figure muted', text: `${g.done}/${g.total}` })]
      : el('span', { class: 'muted', text: g.state === 'no_data' ? 'sem dados' : 'sem conquistas' })),
    el('td', { class: 'c-missing' }, g.state === 'ok' ? missing(g) : null),
    el('td', { class: 'c-hardest' }, h
      ? el('span', { class: 'hardest', title: `${h.name}: ${fmtRarity(h.rarity)} dos jogadores` },
        el('span', { class: 'figure', text: fmtRarity(h.rarity) }), el('span', { class: 'muted', text: h.name }))
      : null),
    el('td', { class: 'c-time figure muted', text: fmtPlaytime(g.playtime_min) }),
    el('td', { class: 'c-activity figure muted', text: fmtWhen(g.last_activity) }),
    el('td', { class: 'c-pin' }, pinButton(g, `pin:${id}`)));
}

function header(view) {
  // "mais perto da platina" é, na tabela, a coluna Faltam do menor para o maior
  const [col, dir] = view.sort === 'closest' ? ['missing', 'asc'] : view.sort.split('_');
  return el('thead', {}, el('tr', {}, COLUMNS.map(([key, label, cls, first]) => {
    const current = col === key;
    const chosen = view.sort.startsWith(`${key}_`);
    return el('th', { scope: 'col', class: cls, 'aria-sort': current ? (dir === 'asc' ? 'ascending' : 'descending') : null },
      button(label, {
        class: 'sort', 'data-fk': `sort:${key}`,
        onclick: () => setView({ sort: `${key}_${chosen ? (dir === 'asc' ? 'desc' : 'asc') : first}` }),
      }, current ? (dir === 'asc' ? 'up' : 'down') : null));
  })));
}

function check(label, field, view) {
  return el('label', { class: 'check' },
    el('input', {
      type: 'checkbox', checked: view[field] === 'show', 'data-fk': `f:${field}`,
      onchange: (e) => setView({ [field]: e.target.checked ? 'show' : 'hide' }),
    }), label);
}

function filters(view, shown, unknown) {
  const select = el('select', { 'data-fk': 'f:store', onchange: (e) => setView({ store: e.target.value }) },
    el('option', { value: 'all', text: 'Todas as lojas' }),
    Object.entries(STORES).map(([value, text]) => el('option', { value, text })));
  select.value = view.store;
  return el('div', { class: 'filters', role: 'group', 'aria-label': 'Filtros' },
    el('label', {}, el('span', { class: 'sr-only', text: 'Loja' }), select),
    el('span', { class: 'muted', text: 'Mostrar também:' }),
    check('Não jogados', 'unplayed', view),
    check('Concluídos', 'completed', view),
    check('Sem conquistas', 'no_achievements', view),
    el('span', { class: 'muted', text: [`${shown} ${shown === 1 ? 'jogo' : 'jogos'}`,
      unknown && `${unknown} sem registro de tempo no fim`].filter(Boolean).join(' · ') }),
    button('Mais perto da platina', {
      class: 'btn push', 'aria-pressed': String(view.sort === 'closest'), 'data-fk': 'f:closest',
      onclick: () => setView({ sort: 'closest' }),
    }, 'target'));
}

export async function biblioteca() {
  const { games, view, accounts } = await call('library_get');
  const title = el('h1', { text: 'Biblioteca' });
  if (!games.length) {
    const errors = storeErrors(accounts);
    return [title, ...errors, errors.length ? null : emptyState('Nenhum jogo ainda', 'Sincronize uma loja para ver seus jogos aqui.',
      el('a', { class: 'btn btn-primary', href: '#/contas', text: 'Ir para Contas' }))].filter(Boolean);
  }

  const errors = storeErrors(accounts, view.store);
  const inStore = games.filter((g) => view.store === 'all' || g.key.store === view.store);
  const skipped = { unplayed: 0, completed: 0, no_achievements: 0 };
  const hiddenByUser = [];
  const shown = [];
  const unknown = [];
  for (const g of inStore) {
    if (g.hidden) { hiddenByUser.push(g); continue; }
    if (!g.pinned) { // fixado ignora os três filtros de esconder
      if (view.unplayed === 'hide' && g.played === 'no') { skipped.unplayed++; continue; }
      if (view.completed === 'hide' && g.state === 'ok' && g.done === g.total) { skipped.completed++; continue; }
      if (view.no_achievements === 'hide' && g.state === 'no_achievements') { skipped.no_achievements++; continue; }
      if (view.unplayed === 'hide' && g.played === 'unknown') { unknown.push(g); continue; }
    }
    shown.push(g);
  }

  const table = el('table', {},
    el('caption', { class: 'sr-only', text: 'Jogos da biblioteca' }),
    header(view),
    el('tbody', {}, shown.map((g) => row(g))),
    unknown.length ? el('tbody', {}, el('tr', { class: 'group-row' }, el('th', { colspan: 2, scope: 'colgroup' },
      button(`Sem registro de tempo (${unknown.length})`, {
        class: 'disclosure', 'aria-expanded': String(unknownOpen), 'data-fk': 'unknown',
        onclick: () => { unknownOpen = !unknownOpen; app.refresh(); },
      }, unknownOpen ? 'down' : 'right')))) : null,
    unknownOpen && unknown.length ? el('tbody', {}, unknown.map((g) => row(g, true))) : null);

  const parts = [
    skipped.unplayed && `${skipped.unplayed} não jogados`,
    skipped.completed && `${skipped.completed} concluídos`,
    skipped.no_achievements && `${skipped.no_achievements} sem conquistas`,
  ].filter(Boolean);

  return [
    title,
    ...errors,
    filters(view, shown.length, unknown.length),
    shown.length || unknown.length
      ? table
      : errors.length && !inStore.length ? null
      : emptyState('Nada com esses filtros', 'Mude a loja ou mostre os jogos escondidos.'),
    el('footer', { class: 'list-footer' },
      parts.length ? el('p', {}, el('span', { class: 'muted', text: `Escondidos: ${parts.join(', ')}. ` }),
        button('Mostrar', {
          class: 'btn-quiet', 'data-fk': 'show-all',
          onclick: () => setView({ unplayed: 'show', completed: 'show', no_achievements: 'show' }),
        }, 'eye')) : null,
      hiddenByUser.length ? el('div', {},
        button(`Ocultos por você (${hiddenByUser.length})`, {
          class: 'disclosure', 'aria-expanded': String(hiddenOpen), 'data-fk': 'hidden',
          onclick: () => { hiddenOpen = !hiddenOpen; app.refresh(); },
        }, hiddenOpen ? 'down' : 'right'),
        hiddenOpen && el('ul', { class: 'plain' }, hiddenByUser.map((g) => el('li', { 'data-row': true },
          el('a', { class: 'game-name', href: gameHref(g.key), text: g.name, 'data-main': true }),
          button('Mostrar de novo', { class: 'btn-quiet', 'data-fk': `unhide:${keyId(g.key)}`, onclick: () => setHidden(g, false) }, 'eye'))))) : null),
    kbdHint(['↑↓', 'navegar'], ['Enter', 'abrir'], ['F', 'fixar'], ['/', 'buscar']),
  ];
}
