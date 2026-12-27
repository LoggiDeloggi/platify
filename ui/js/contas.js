import { call } from './api.js';
import { el, button, app, openTarget, toast, errorFull, emptyState, fmtDate, STORES } from './ui.js';

const busy = new Set(); // lojas com login em andamento (sobrevive a redesenhos)
const failures = new Map(); // erro do último login digitado
const drafts = new Map(); // código colado e ainda não aceito nem recusado
const reentering = new Set(); // "Entrar de novo" aberto

function loginForm(store) {
  const input = el('input', {
    type: 'text', autocomplete: 'off', spellcheck: 'false', 'data-fk': `code:${store}`, disabled: busy.has(store),
    'aria-describedby': `ajuda-${store}`, oninput: (e) => drafts.set(store, e.target.value),
  });
  input.value = drafts.get(store) ?? '';
  return el('form', {
    class: 'login',
    onsubmit: async (e) => {
      e.preventDefault();
      const text = input.value.trim();
      if (!text) { input.focus(); return; }
      busy.add(store);
      failures.delete(store);
      drafts.set(store, text);
      await app.refresh();
      try {
        await call('login_submit', { store, text });
        drafts.delete(store);
        reentering.delete(store);
        toast(`${STORES[store]} conectada.`);
      } catch (err) {
        failures.set(store, err);
        if (err?.code !== 'busy') drafts.delete(store); // ocupado: o código continua lá
      }
      busy.delete(store);
      await app.refresh();
    },
  },
  el('label', {}, el('span', { text: 'Código de login' }), input),
  el('button', { type: 'submit', class: 'btn', disabled: busy.has(store), 'data-fk': `send:${store}` },
    busy.has(store) ? 'Entrando...' : 'Entrar'),
  el('p', { class: 'muted', id: `ajuda-${store}`,
    text: 'Abra o login, entre na conta e cole aqui o que aparecer: endereço, JSON ou código.' }));
}

function account(a) {
  const name = STORES[a.store];
  const failed = failures.get(a.store);
  const corrupt = a.error?.code === 'corrupt';
  const main = a.store === 'steam'
    ? button('Abrir .env', { class: a.connected && !a.error ? 'btn' : 'btn btn-primary', 'data-fk': 'env',
      onclick: () => openTarget({ kind: 'env' }) }, 'external')
    : button('Abrir login', { class: a.connected && !a.error ? 'btn' : 'btn btn-primary', 'data-fk': `login:${a.store}`,
      onclick: () => openTarget({ kind: 'login', store: a.store }) }, 'external');

  let login = a.store !== 'steam' && loginForm(a.store);
  if (login && a.connected && !a.error && !failed && !busy.has(a.store)) {
    login = el('details', {
      class: 'login-more', open: reentering.has(a.store),
      ontoggle: (e) => reentering[e.target.open ? 'add' : 'delete'](a.store),
    }, el('summary', { 'data-fk': `again:${a.store}`, text: 'Entrar de novo' }), login);
  }

  return el('li', { class: 'account' },
    el('h2', { text: name }),
    el('div', { class: 'account-status' },
      el('p', {}, el('strong', { text: a.connected ? 'Conectada' : 'Desconectada' }),
        el('span', { class: 'muted', text: ` · Último sync: ${fmtDate(a.last_sync)}` })),
      a.error && el('p', { class: 'danger', text: errorFull(a.error) }),
      corrupt && el('p', { class: 'muted', text: 'O cache desta loja não foi alterado. Verifique o arquivo na pasta de dados.' }),
      a.store === 'steam' && (a.error?.code === 'auth' || !a.connected)
        && el('p', { class: 'muted', text: 'Corrija a chave no arquivo .env e sincronize de novo.' })),
    el('div', { class: 'actions' },
      main,
      button('Sincronizar', { class: 'btn', disabled: !a.connected && a.store !== 'steam', 'aria-label': `Sincronizar ${name}`, 'data-fk': `sync:${a.store}`,
        onclick: () => app.startSync(a.store) }, 'sync')),
    login,
    failed && el('p', { class: 'danger login-error', role: 'alert', text: errorFull(failed) }));
}

export async function contas() {
  const { accounts } = await call('library_get');
  return [
    el('h1', { text: 'Contas' }),
    el('p', { class: 'muted', text: 'Tudo fica neste computador. A internet é usada para falar com as lojas.' }),
    accounts.length
      ? el('ul', { class: 'accounts' }, accounts.map(account))
      : emptyState('Nenhuma loja disponível', 'Reabra o aplicativo para carregar as contas.'),
  ];
}
