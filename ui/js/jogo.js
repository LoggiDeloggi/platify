import { call } from './api.js';
import { tipsBlock, el, button, act, app, cover, progress, missing, pinButton, setHidden, setPlayed, openTarget,
  noteBox, noteToggle, achievementRow, emptyState, kbdHint, keyId, fmtPlaytime, fmtWhen, STORES } from './ui.js';

const ORDERS = [ // "rarity_desc" = maior porcentagem primeiro = comuns
  ['rarity_desc', 'Mais comuns primeiro'],
  ['rarity_asc', 'Mais raras primeiro'],
  ['name_asc', 'Nome (A a Z)'],
  ['name_desc', 'Nome (Z a A)'],
  ['date_desc', 'Feitas mais recentes'],
  ['date_asc', 'Feitas mais antigas'],
];

const setView = (view) => act(() => call('view_set', { view }));

function toolbar(view) {
  const select = el('select', { 'data-fk': 'ach-sort', onchange: (e) => setView({ ach_sort: e.target.value }) },
    ORDERS.map(([value, text]) => el('option', { value, text })));
  select.value = view.ach_sort;
  return el('div', { class: 'filters' },
    el('label', {}, el('span', { class: 'muted', text: 'Ordenar ' }), select),
    el('label', { class: 'check' },
      el('input', {
        type: 'checkbox', checked: view.hide_done, 'data-hidedone': true, 'data-fk': 'hide-done',
        onchange: (e) => setView({ hide_done: e.target.checked }),
      }), 'Esconder feitas'));
}

export async function jogo(store, id) {
  const key = { store, id };
  const [detail, { view }] = await Promise.all([call('game_get', { key }), call('library_get')]);
  const { game, prefs, achievements, steam_guides, manual } = detail;
  const borrow = store === 'steam' ? null
    : button('Usar a lista da Steam', {
      class: 'btn', 'data-fk': 'steam-list', onclick: () => act(() => call('steam_list_attach', { key })),
    }, 'external');
  const fk = keyId(key);
  const visible = view.hide_done ? achievements.filter((a) => !a.done) : achievements;
  const note = noteBox(`gamenote:${fk}`, prefs.note, `Nota sobre ${game.name}`, async (text) => {
    await call('game_prefs_set', { key, prefs: { note: text } });
    prefs.note = text;
  });
  note.prepend(el('h2', { text: 'Nota do jogo' }));

  let list;
  if (game.state === 'no_data') {
    list = emptyState('Sem dados de conquistas', 'A busca deste jogo na loja falhou. Sincronize para tentar de novo.',
      button(`Sincronizar ${STORES[store]}`, { class: 'btn', 'data-fk': 'sync-store', onclick: () => app.startSync(store) }, 'sync'),
      borrow);
  } else if (!achievements.length) {
    list = emptyState('Este jogo não tem conquistas', borrow
      ? `A ${STORES[store]} não enviou nenhuma. Se o jogo tem conquistas, use a lista da Steam e marque à mão.`
      : 'Não há o que platinar aqui.', ...(borrow ? [borrow] : []));
  } else if (!visible.length) {
    list = emptyState('Platina completa', 'Todas as conquistas estão feitas.',
      button('Mostrar as feitas', { class: 'btn', 'data-fk': 'show-done', onclick: () => setView({ hide_done: false }) }, 'eye'));
  } else {
    const rows = visible.map((a) => achievementRow({ key, a, steamGuides: steam_guides, manual }));
    const status = el('p', { class: 'muted' });
    list = el('div', {}, status, el('ul', { class: 'ach-list' }, rows));
    // as dicas vêm da internet: a tela não espera por elas
    call('tips_get', { key }).then((tips) => rows.forEach((row) => {
      const block = tipsBlock(tips.filter((t) => t.achievement === row.dataset.ach), true);
      if (block) row.querySelector('.ach-body').append(block);
    })).catch(() => { status.textContent = 'Não foi possível buscar as dicas da comunidade.'; });
  }

  return [
    el('a', { class: 'back', href: app.back, 'data-fk': 'back' }, 'Voltar (Esc)'),
    el('header', { class: 'game-head', 'data-page': true },
      cover(game, 'cover-page'),
      el('div', { class: 'game-head-body' },
        el('h1', { class: 'game-name', text: game.name }),
        el('p', { class: 'muted', text: [STORES[store], `Tempo: ${fmtPlaytime(game.playtime_min)}`,
          `Última atividade: ${fmtWhen(game.last_activity)}`, game.hidden && 'Oculto'].filter(Boolean).join(' · ') }),
        game.state === 'ok'
          ? el('p', { class: 'hunt-progress' }, progress(game), el('span', { class: 'figure muted', text: `${game.done} de ${game.total}` }))
          : null,
        el('div', { class: 'actions' },
          pinButton(game, `pin:${fk}`, true),
          prefs.played === 'yes'
            ? button('Remover "já joguei"', { class: 'btn', 'data-fk': 'played', onclick: () => setPlayed(game, null) })
            : game.played !== 'yes'
              ? button('Já joguei', { class: 'btn', 'data-fk': 'played', onclick: () => setPlayed(game, 'yes') }, 'check')
              : null,
          button(game.hidden ? 'Mostrar de novo' : 'Ocultar', {
            class: 'btn', 'data-fk': 'hide', onclick: () => setHidden(game, !game.hidden),
          }, game.hidden ? 'eye' : 'eye-off'),
          steam_guides ? button('Guias na Steam', {
            class: 'btn', 'data-fk': 'guides', onclick: () => openTarget({ kind: 'game_guides', key }),
          }, 'external') : null,
          noteToggle(`game:${fk}`, note, prefs.note, 'btn'))),
      missing(game)),
    note,
    el('section', { 'aria-labelledby': 'h-conquistas' },
      el('h2', { id: 'h-conquistas', text: 'Conquistas' }),
      manual ? el('p', { class: 'muted', text: 'Lista da Steam, marcada à mão: o sync não atualiza este progresso.' }) : null,
      achievements.length ? toolbar(view) : null,
      list),
    kbdHint(['↑↓', 'navegar'], ['Enter', 'guia'], ['T', 'rastrear'], ['F', 'fixar'], ['H', 'mostrar feitas'], ['Esc', 'voltar']),
  ];
}
