import { call, listen } from './api.js';
import { app, el, skeleton, errorState, errorText, toast, undoLast, button, cover, gameHref, storeErrors, STORES } from './ui.js';
import { cacada } from './cacada.js';
import { biblioteca } from './biblioteca.js';
import { jogo } from './jogo.js';
import { contas } from './contas.js';

const screens = { cacada, biblioteca, jogo, contas };
const main = document.getElementById('conteudo');
let generation = 0;
let previousList = '#/cacada';

const route = () => {
  const [name = '', ...args] = location.hash.replace(/^#\/?/, '').split('/');
  return name in screens ? { name, args: args.map(decodeURIComponent) } : { name: 'cacada', args: [] };
};

/* Troca o conteúdo sem perder foco, posição e texto sendo digitado. */
function swap(nodes) {
  const active = document.activeElement;
  const inMain = active !== main && main.contains(active);
  const fk = inMain ? active.dataset.fk : null;
  const rows = [...main.querySelectorAll('[data-row]')];
  const rowIndex = inMain ? rows.indexOf(active.closest('[data-row]')) : -1;
  const typing = fk && active.matches('textarea, input[type="text"]')
    ? { value: active.value, start: active.selectionStart, end: active.selectionEnd } : null;
  const y = window.scrollY;

  main.replaceChildren(...[nodes].flat().filter(Boolean)); // replaceChildren escreveria "null"

  if (inMain) {
    let target = fk && main.querySelector(`[data-fk="${CSS.escape(fk)}"]`);
    // o botão sumiu ("Já joguei"): fica no mesmo jogo
    if (!target && fk?.startsWith('played:')) target = main.querySelector(`[data-fk="${CSS.escape(fk.replace('played', 'open'))}"]`);
    if (!target || target.disabled || !target.offsetParent) {
      const now = [...main.querySelectorAll('[data-row]')].filter((r) => r.offsetParent);
      target = now[Math.min(Math.max(rowIndex, 0), now.length - 1)]?.querySelector('[data-main]') ?? main;
    }
    target.focus({ preventScroll: true });
    if (typing && target.dataset.fk === fk && !target.disabled) {
      target.value = typing.value;
      target.hidden = false;
      target.parentElement.hidden = false;
      target.focus();
      target.setSelectionRange(typing.start, typing.end);
    }
  }
  window.scrollTo(0, y);
}

async function render({ navigation = false } = {}) {
  const mine = ++generation;
  const { name, args } = route();
  if (navigation) {
    main.replaceChildren(skeleton(name === 'biblioteca' ? 10 : 5));
    window.scrollTo(0, 0);
  }
  try {
    const nodes = await screens[name](...args);
    if (mine === generation) swap(nodes);
  } catch (e) {
    console.warn('tela', name, e?.code ?? e);
    if (mine === generation) swap(errorState(e, () => render({ navigation: true })));
  }
}
app.refresh = () => render();

function navigate() {
  const { name } = route();
  if (name !== 'jogo') previousList = `#/${name}`;
  app.back = previousList;
  for (const a of document.querySelectorAll('nav a')) {
    const current = a.hash === `#/${name}` || (name === 'jogo' && a.hash === previousList);
    if (current) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
  }
  document.title = `${{ cacada: 'Caçada', biblioteca: 'Biblioteca', jogo: 'Jogo', contas: 'Contas' }[name]} · Platify`;
  render({ navigation: true }).then(() => {
    if (document.activeElement === document.body) main.focus({ preventScroll: true });
  });
}

/* ---------- sincronização ---------- */
const syncButton = document.getElementById('sync');
const syncText = document.getElementById('sync-text');
const syncBar = document.getElementById('sync-bar');
const announce = document.getElementById('announce');
const syncErrors = new Set();
let running = false;

function showSync(s) {
  running = s.running;
  syncButton.disabled = s.running;
  syncBar.hidden = !s.running;
  if (!s.running) return;
  const where = s.store ? `${STORES[s.store]}: ` : '';
  const count = s.total ? `${s.current} de ${s.total} · ` : '';
  syncText.textContent = `${where}${count}${s.label}`;
  if (s.total) { syncBar.max = s.total; syncBar.value = s.current; } else syncBar.removeAttribute('value');
}

async function startSync(store = null) {
  if (running) { toast(errorText({ code: 'busy' })); return; }
  const previous = syncText.textContent;
  syncErrors.clear();
  try {
    showSync({ running: true, store, current: 0, total: 0, label: 'Sincronizando' });
    announce.textContent = 'Sincronização iniciada';
    await call('sync_start', { store });
  } catch (e) {
    showSync({ running: false });
    // ocupado = outro login ou outro processo: nada aqui mudou
    syncText.textContent = e?.code === 'busy' ? previous : 'Não sincronizou';
    toast(errorText(e));
  }
}
app.startSync = startSync;

async function watchSync() {
  await listen('sync:progress', showSync);
  await listen('sync:error', (account) => {
    syncErrors.add(STORES[account.store]);
    toast(`${STORES[account.store]}: ${errorText(account.error)} Veja em Contas.`);
  });
  await listen('sync:done', (s) => {
    showSync(s);
    const time = new Date().toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' });
    syncText.textContent = syncErrors.size ? `Falhou em ${[...syncErrors].join(' e ')}`
      : s.failed ? `${s.failed} ${s.failed === 1 ? 'falha' : 'falhas'} às ${time}`
      : `Sincronizado às ${time}`;
    syncText.title = s.label;
    if (s.failed) toast(s.label);
    announce.textContent = `Sincronização terminada. ${s.label}`;
    syncErrors.clear();
    // o automático não pode redesenhar a tela enquanto você digita uma nota
    if (!document.activeElement?.matches('input, textarea')) render();
  });
  const status = await call('sync_status');
  if (status.running) showSync(status);
}

/* ---------- busca ---------- */
const dialog = document.getElementById('busca');
const input = document.getElementById('busca-campo');
const results = document.getElementById('busca-lista');
let games = null;
let accounts = [];

const fold = (s) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

function search() {
  if (!games) return;
  const q = fold(input.value.trim());
  const found = games.filter((g) => fold(g.name).includes(q))
    .sort((a, b) => a.name.localeCompare(b.name, 'pt-BR', { numeric: true }));
  results.replaceChildren(...(found.length
    ? found.slice(0, 40).map((g) => el('li', {}, el('a', { href: gameHref(g.key), onclick: () => dialog.close() },
      cover(g, 'cover-small'),
      el('span', { class: 'result-name', text: g.name }),
      el('span', { class: 'muted', text: [STORES[g.key.store], g.hidden && 'oculto',
        g.state === 'ok' && (g.total === g.done ? 'completo' : `faltam ${g.total - g.done}`)].filter(Boolean).join(' · ') }))))
    : nothing()));
}

/* loja com erro pode ser o motivo de não achar: nunca passa por "não existe" */
function nothing() {
  const errors = storeErrors(accounts);
  return errors.length
    ? errors.map((p) => el('li', { onclick: (e) => { if (e.target.closest('a')) dialog.close(); } }, p))
    : [el('li', { class: 'muted', text: 'Nenhum jogo com esse nome.' })];
}

async function openSearch() {
  if (dialog.open) return;
  dialog.showModal();
  input.value = '';
  games = null;
  results.replaceChildren(el('li', { class: 'muted', text: 'Carregando' }));
  try {
    ({ games, accounts } = await call('library_get')); // inclui ocultos e não jogados
    search();
  } catch (e) {
    results.replaceChildren(el('li', { class: 'danger', text: errorText(e) }));
  }
}

input.addEventListener('input', search);
dialog.addEventListener('keydown', (e) => {
  const links = [...results.querySelectorAll('a')];
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    const i = links.indexOf(document.activeElement);
    const next = e.key === 'ArrowDown' ? i + 1 : i - 1;
    (next < 0 ? input : links[Math.min(next, links.length - 1)])?.focus();
  } else if (e.key === 'Enter' && document.activeElement === input && links[0]) {
    e.preventDefault();
    links[0].click();
  }
});
dialog.addEventListener('click', (e) => { if (e.target === dialog) dialog.close(); });

/* ---------- teclado ---------- */
document.addEventListener('keydown', (e) => {
  const mod = e.ctrlKey || e.metaKey;
  if (mod && e.key.toLowerCase() === 'k') { e.preventDefault(); openSearch(); return; }
  if (dialog.open || e.altKey) return;
  const active = document.activeElement;
  const editing = active.matches('textarea, select, input:not([type="checkbox"])');
  if (e.key === 'Escape') {
    if (editing) active.blur();
    else if (route().name === 'jogo') location.hash = app.back;
    return;
  }
  if (editing) return;
  if (mod) {
    if (e.key.toLowerCase() === 'z' && undoLast()) e.preventDefault();
    return;
  }

  const row = active.closest('[data-row]');
  const click = (selector) => {
    const target = row?.querySelector(selector) ?? row?.closest('[data-game]')?.querySelector(selector)
      ?? main.querySelector(`[data-page] ${selector}`);
    if (target) { e.preventDefault(); target.click(); }
  };

  if (e.key === '/') { e.preventDefault(); openSearch(); }
  else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    const rows = [...main.querySelectorAll('[data-row]')].filter((r) => r.offsetParent);
    const i = rows.indexOf(row);
    if (!rows.length || (i < 0 && active !== document.body && active !== main)) return;
    const next = rows[Math.max(0, Math.min(rows.length - 1, i < 0 ? 0 : i + (e.key === 'ArrowDown' ? 1 : -1)))];
    e.preventDefault();
    next.querySelector('[data-main]')?.focus();
    next.scrollIntoView({ block: 'nearest' });
  } else if (e.repeat) return;
  else if (e.key.toLowerCase() === 'f') click('[data-pin]');
  else if (e.key.toLowerCase() === 't') click('[data-track]');
  else if (e.key.toLowerCase() === 'h') main.querySelector('[data-hidedone]')?.click();
});

/* o cabeçalho fixo da tabela fica logo abaixo da barra, que muda de altura */
new ResizeObserver(([bar]) => document.documentElement.style.setProperty('--bar-h', `${bar.target.offsetHeight}px`))
  .observe(document.querySelector('.bar'));

document.getElementById('abrir-busca').addEventListener('click', openSearch);
syncButton.addEventListener('click', () => startSync());
document.getElementById('pular').addEventListener('click', (e) => { e.preventDefault(); main.focus(); });
window.addEventListener('hashchange', navigate);

watchSync().catch((e) => {
  syncText.textContent = 'Sync indisponível';
  syncText.title = errorText(e);
});
navigate();
