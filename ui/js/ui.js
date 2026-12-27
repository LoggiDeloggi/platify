// Peças compartilhadas pelas telas. Texto das lojas entra só por textContent.
import { call } from './api.js';

export const app = { refresh: async () => {} }; // main.js preenche

export function el(tag, props = {}, ...kids) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v === null || v === undefined || v === false) continue;
    if (k === 'class') node.className = v;
    else if (k === 'text') node.textContent = v;
    else if (k.startsWith('on')) node.addEventListener(k.slice(2), v);
    else node.setAttribute(k, v === true ? '' : v);
  }
  node.append(...kids.flat().filter((c) => c !== null && c !== undefined && c !== false));
  return node;
}

export function icon(name) {
  const NS = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('class', 'icon');
  svg.setAttribute('aria-hidden', 'true');
  const use = document.createElementNS(NS, 'use');
  use.setAttribute('href', `icons.svg#${name}`);
  svg.append(use);
  return svg;
}

export const button = (label, props = {}, iconName) =>
  el('button', { type: 'button', ...props }, iconName && icon(iconName), label);

export const STORES = { steam: 'Steam', gog: 'GOG', epic: 'Epic' };
export const keyId = (k) => `${k.store}:${k.id}`;
export const sameKey = (a, b) => a.store === b.store && a.id === b.id;
export const gameHref = (k) => `#/jogo/${k.store}/${encodeURIComponent(k.id)}`;

const number = new Intl.NumberFormat('pt-BR', { maximumFractionDigits: 1 });
const date = new Intl.DateTimeFormat('pt-BR');

export const fmtRarity = (r) => (r === null ? 'sem dado' : `${number.format(r)}%`);
export const fmtDate = (s) => (s ? date.format(new Date(s * 1000)) : 'sem registro');
export function fmtWhen(s) {
  if (!s) return 'sem registro';
  const day = (d) => new Date(d).setHours(0, 0, 0, 0);
  const days = Math.round((day(Date.now()) - day(s * 1000)) / 864e5);
  if (days <= 0) return 'hoje';
  if (days === 1) return 'ontem';
  return days < 30 ? `há ${days} dias` : fmtDate(s);
}
export function fmtPlaytime(min) {
  if (min === null) return 'sem registro';
  return min < 60 ? `${min} min` : `${number.format(Math.round(min / 60))} h`;
}

export function errorText(e) {
  return {
    auth: 'Não foi possível acessar a conta.',
    network: 'Falha de conexão.',
    busy: 'Já há uma sincronização ou login em andamento.',
    corrupt: 'Um arquivo de dados está ilegível. Nada foi gravado.',
    not_found: 'Não encontrado.',
    invalid: 'O valor informado não é válido.',
  }[e?.code] ?? 'Algo deu errado.';
}

/* as mensagens do Rust começam em minúscula */
export const detail = (e) => {
  const m = e?.message ?? '';
  // "prefs.json" e nomes de host não ganham maiúscula
  return /^[\w-]+(\.[\w-]+)+/.test(m) ? m : m.slice(0, 1).toUpperCase() + m.slice(1);
};
export const errorFull = (e) => `${errorText(e)} ${detail(e)}`.trim();

export function cover(game, extra = '') {
  const box = el('span', { class: `cover ${extra}`, 'aria-hidden': 'true' });
  if (game?.has_cover) {
    const name = `${game.key.store}-${game.key.id.replace(/[^A-Za-z0-9-]/g, '_')}`;
    const img = el('img', { alt: '', src: `http://cover.localhost/${name}.jpg` });
    img.addEventListener('error', () => img.remove());
    box.append(img);
  }
  return box;
}

export function progress(game) {
  return el('progress', {
    max: game.total || 1,
    value: game.done,
    'aria-label': `${game.done} de ${game.total} conquistas`,
  });
}

/** O número que falta: o elemento mais forte da linha. */
export function missing(game) {
  if (game.state !== 'ok') {
    return el('span', { class: 'missing none', text: game.state === 'no_data' ? 'sem dados' : 'sem conquistas' });
  }
  const n = game.total - game.done;
  if (!n) return el('span', { class: 'missing none' }, icon('check'), 'completo');
  return el('span', { class: 'missing' },
    el('span', { class: 'sr-only', text: n === 1 ? 'falta ' : 'faltam ' }),
    el('strong', { text: n }),
    el('span', { class: 'missing-label', 'aria-hidden': 'true', text: n === 1 ? 'falta' : 'faltam' }));
}

/* ---------- aviso com desfazer ---------- */
let toastTimer;
let pendingUndo = null;

export function toast(message, undo) {
  const region = document.getElementById('toast');
  clearTimeout(toastTimer);
  const close = () => { pendingUndo = null; region.replaceChildren(); };
  pendingUndo = undo && (async () => {
    close();
    if (await act(undo)) toast('Desfeito.');
  });
  region.replaceChildren(el('div', { class: 'toast-box' },
    el('span', { text: message }),
    pendingUndo && button('Desfazer', { onclick: () => pendingUndo?.() }),
    pendingUndo && el('kbd', { text: 'Ctrl+Z' })));
  const arm = () => { clearTimeout(toastTimer); toastTimer = setTimeout(close, 8000); };
  const box = region.firstElementChild;
  // o prazo para enquanto o ponteiro ou o foco estão no aviso
  box.addEventListener('pointerenter', () => clearTimeout(toastTimer));
  box.addEventListener('pointerleave', arm);
  box.addEventListener('focusin', () => clearTimeout(toastTimer));
  box.addEventListener('focusout', arm);
  arm();
}
export const undoLast = () => (pendingUndo ? (pendingUndo(), true) : false);

/** Executa uma ação, atualiza a tela e mostra o erro se falhar. */
export async function act(fn) {
  try {
    await fn();
    return true;
  } catch (e) {
    toast(errorFull(e));
    return false;
  } finally {
    await app.refresh();
  }
}

/* ---------- ações ---------- */
const setGame = (key, prefs) => call('game_prefs_set', { key, prefs });

export async function togglePin(game) {
  const pin = !game.pinned;
  if (!(await act(() => setGame(game.key, { playing: pin })))) return;
  if (pin) toast(`${game.name} fixado em "Jogando agora".`);
  else toast(`${game.name} desafixado.`, () => setGame(game.key, { playing: true }));
}

export async function setHidden(game, hidden) {
  if (!(await act(() => setGame(game.key, { hidden })))) return;
  if (hidden) toast(`${game.name} ocultado. Ele continua na busca (Ctrl+K).`, () => setGame(game.key, { hidden: false }));
  else toast(`${game.name} voltou para as listas.`);
}

export async function setPlayed(game, played) {
  let before;
  const ok = await act(async () => {
    before = (await call('game_get', { key: game.key })).prefs.played;
    await setGame(game.key, { played });
  });
  if (ok) {
    toast(played ? `${game.name} marcado como jogado.` : `Marcação de ${game.name} removida.`,
      () => setGame(game.key, { played: before }));
  }
}

/** Secreta sem nome vem com o id no lugar. */
export const achName = (a) => (a.hidden && !a.description && a.name === a.id ? 'Conquista secreta' : a.name);

export async function toggleTrack(key, a) {
  const set = (prefs) => call('achievement_prefs_set', { key, achievement: a.id, prefs });
  if (!(await act(() => set({ tracked: !a.tracked })))) return;
  if (a.tracked) toast(`Parou de rastrear "${achName(a)}".`, () => set({ tracked: true, order: a.order }));
  else toast(`Rastreando "${achName(a)}".`);
}

export const openTarget = async (target) => {
  try { await call('open_target', { target }); } catch (e) { toast(errorFull(e)); }
};

export function pinButton(game, fk, withLabel = false) {
  const label = game.pinned ? 'Desafixar' : 'Fixar';
  const b = button(withLabel ? label : null, {
    class: withLabel ? 'btn' : 'btn-icon',
    'aria-pressed': withLabel ? null : String(game.pinned), // com rótulo, o texto já diz o estado
    'aria-label': withLabel ? null : `Fixar ${game.name}`,
    title: `${label} (F)`,
    'data-pin': true,
    'data-fk': fk,
    onclick: () => togglePin(game),
  }, game.pinned ? 'pin-on' : 'pin');
  return b;
}

/* ---------- nota ---------- */
const openNotes = new Set();

/** Campo de nota que grava sozinho (sem botão Salvar). */
export function noteBox(fk, value, label, save) {
  let timer;
  const status = el('span', { class: 'muted note-status', role: 'status' });
  const flush = async (text) => {
    clearTimeout(timer);
    try { await save(text); status.textContent = 'Nota salva'; }
    catch (e) { status.textContent = `Não salvou. ${errorText(e)}`; }
  };
  const area = el('textarea', {
    rows: 2,
    'aria-label': label,
    placeholder: 'Anote o que falta fazer, onde fica, o que salvar antes...',
    'data-fk': fk,
    oninput: (e) => {
      clearTimeout(timer);
      status.textContent = '';
      timer = setTimeout(flush, 600, e.target.value);
    },
    onchange: (e) => flush(e.target.value),
  });
  area.value = value;
  return el('div', { class: 'note' }, area, status);
}

/** Botão "Nota": mostra ou esconde `box` (um noteBox) e lembra disso entre redesenhos. */
export function noteToggle(id, box, filled, cls = 'btn-quiet') {
  box.hidden = !openNotes.has(id) && !filled;
  return button('Nota', {
    class: cls,
    'aria-expanded': String(!box.hidden),
    'data-fk': `notebtn:${id}`,
    onclick: (e) => {
      box.hidden = !box.hidden;
      openNotes[box.hidden ? 'delete' : 'add'](id);
      e.currentTarget.setAttribute('aria-expanded', String(!box.hidden));
      if (!box.hidden) box.querySelector('textarea').focus();
    },
  }, 'note');
}

/** Linha de conquista, usada na Caçada e no Jogo. */
export function achievementRow({ key, a, steamGuides, manual, extra = [] }) {
  const id = `${keyId(key)}:${a.id}`;
  const secret = a.hidden && !a.description;
  const note = noteBox(`note:${id}`, a.note, `Nota sobre ${achName(a)}`, async (text) => {
    await call('achievement_prefs_set', { key, achievement: a.id, prefs: { note: text } });
    a.note = text;
  });
  // o Enter da linha abre o guia: nunca muda o que está rastreado
  const guide = (site, label, main) => button(label, {
    class: 'btn-quiet',
    'data-main': main,
    'data-fk': `${site}:${id}`,
    onclick: () => openTarget({ kind: 'guide', key, achievement: a.id, site }),
  }, 'external');

  return el('li', { class: `ach ${a.done ? 'is-done' : ''}`, 'data-row': true, 'data-ach': a.id },
    el('span', { class: 'ach-mark' }, a.done ? icon('check') : null),
    el('div', { class: 'ach-body' },
      el('p', { class: 'ach-title' },
        el('span', { class: 'ach-name', text: achName(a) }),
        a.done && el('span', { class: 'muted', text: a.unlocked_at ? `feita em ${fmtDate(a.unlocked_at)}` : 'feita' })),
      el('p', { class: secret ? 'muted' : null, text: secret ? 'A loja não informa a descrição' : a.description }),
      note),
    el('p', { class: 'ach-rarity', title: 'Jogadores que têm esta conquista' },
      el('span', { class: 'figure', text: fmtRarity(a.rarity) }),
      el('span', { class: 'muted', text: a.rarity === null ? 'raridade' : 'dos jogadores' })),
    el('div', { class: 'ach-actions' },
      manual && button(a.done ? 'Desmarcar' : 'Marcar como feita', {
        class: 'btn', 'data-fk': `done:${id}`,
        onclick: () => act(() => call('achievement_prefs_set', { key, achievement: a.id, prefs: { done: !a.done } })),
      }, 'check'),
      button(a.tracked ? 'Rastreando' : 'Rastrear', {
        class: 'btn',
        'aria-pressed': String(a.tracked),
        'data-track': true,
        'data-fk': `track:${id}`,
        title: 'Rastrear (T)',
        onclick: () => toggleTrack(key, a),
      }, 'target'),
      steamGuides && guide('steam', 'Guia na Steam', true),
      guide('web', 'Buscar na web', !steamGuides),
      noteToggle(id, note, a.note),
      button('Mandar dica', {
        class: 'btn-quiet', 'data-fk': `newtip:${id}`,
        onclick: () => openTarget({ kind: 'new_tip', key, achievement: a.id }),
      }, 'external'),
      extra));
}

/* ---------- dicas da comunidade ---------- */
/** Fechado por padrão (spoiler). Texto de terceiros: só textContent. A ordem já vem do Rust. */
export function tipsBlock(tips, canVote) {
  if (!tips.length) return null;
  return el('details', { class: 'tips' },
    el('summary', { text: `Dicas (${tips.length})` }),
    el('ul', {}, tips.map((t) => el('li', { class: t.troll ? 'muted' : null },
      el('p', { class: 'tip-text', text: t.text }),
      el('p', { class: 'muted', text: [t.troll && 'Marcada como troll', `por ${t.author}`, `${t.up} a favor, ${t.down} contra`]
        .filter(Boolean).join(' · ') }),
      canVote && button('Votar no GitHub', { class: 'btn-quiet', onclick: () => openTarget({ kind: 'tip', number: t.number }) },
        'external')))));
}

/* ---------- estados ---------- */
export function skeleton(rows = 6) {
  return el('div', { class: 'skeleton', role: 'status' },
    el('span', { class: 'sr-only', text: 'Carregando' }),
    el('div', { class: 'sk sk-title' }),
    Array.from({ length: rows }, () => el('div', { class: 'sk sk-row' })));
}

export function emptyState(title, text, ...actions) {
  return el('div', { class: 'state' }, el('h2', { text: title }), el('p', { class: 'muted', text }),
    actions.length ? el('div', { class: 'actions' }, actions) : null);
}

export function errorState(e, retry) {
  return el('div', { class: 'state state-error', role: 'alert' },
    el('h2', { text: 'Não foi possível carregar' }),
    el('p', { text: errorText(e) }),
    e?.message && el('p', { class: 'muted', text: detail(e) }),
    el('div', { class: 'actions' }, button('Tentar de novo', { class: 'btn', onclick: retry }, 'sync')));
}

/** Loja com erro nunca passa por lista vazia: aviso no topo, com o caminho para Contas. */
export const storeErrors = (accounts, store = 'all') => accounts
  .filter((a) => a.error && (store === 'all' || a.store === store))
  .map((a) => el('p', { class: 'danger' },`${STORES[a.store]}: ${errorText(a.error)} `,
    el('a', { href: '#/contas', text: 'Ver em Contas' })));

export const kbdHint =(...pairs) => el('p', { class: 'hints muted' },
  pairs.map(([k, what]) => el('span', {}, el('kbd', { text: k }), ` ${what}`)));
