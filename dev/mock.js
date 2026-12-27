// Tauri de mentira para o dev server. Nunca vai para ui/.
// ?estado=vazio|carregando|erro   ?dados=grande (~230 jogos) | semcaca (nada fixado nem rastreado)
(() => {
  const q = new URLSearchParams(location.search);
  const estado = q.get('estado');
  const dados = q.get('dados');
  const fx = structuredClone(window.__FIXTURE__);
  const lib = fx.library;
  const details = fx.details;
  const id = (k) => `${k.store}:${k.id}`;
  const listeners = {};
  const emit = (name, payload) => (listeners[name] ?? []).forEach((fn) => fn({ payload }));
  const fail = (code, message) => { throw { code, message }; };

  if (dados === 'grande') {
    const words = ['Farol', 'Maré', 'Jardim', 'Oficina', 'Crônicas', 'Relojoeiro', 'Ferrovia', 'Caderno', 'Sino', 'Vale'];
    const tails = ['de Sal', 'Orbital', 'do Norte', 'Fantasma', 'de Vidro', 'sem Fim', 'das Cinzas', 'Perdido'];
    const plan = [['epic', 'unknown', 115], ['steam', 'unknown', 36], ['gog', 'yes', 40], ['steam', 'yes', 30]];
    let n = 0;
    for (const [store, played, count] of plan) {
      for (let i = 0; i < count; i++, n++) {
        const key = { store, id: `x${n}` };
        const total = 8 + (n % 40);
        const done = played === 'yes' ? (n * 7) % total : 0;
        const rarity = 1 + (n % 60) / 2;
        lib.games.push({
          key, name: `${words[n % words.length]} ${tails[n % tails.length]} ${n}`, done, total, state: 'ok', played,
          playing: false, pinned: false, hidden: false, playtime_min: played === 'yes' ? 30 + n * 11 : null,
          last_activity: played === 'yes' ? 1795000000 - n * 90000 : null,
          hardest_left: { id: 'A', name: 'Sem nenhum arranhão até o fim da campanha', rarity }, tracked: 0, has_cover: n % 50 === 0,
        });
      }
    }
  }
  if (dados === 'semcaca') {
    for (const g of lib.games) Object.assign(g, { pinned: false, playing: false, tracked: 0 });
    for (const d of Object.values(details)) for (const a of d.achievements) a.tracked = false;
  }
  const allGames = lib.games;
  if (estado === 'vazio') {
    lib.games = [];
    for (const a of lib.accounts) Object.assign(a, { connected: false, last_sync: null, error: null });
  }

  const prefs = new Map();
  for (const [k, d] of Object.entries(details)) prefs.set(k, d.prefs);
  const prefsOf = (k) => {
    if (!prefs.has(id(k))) prefs.set(id(k), { playing: false, hidden: false, played: null, note: '' });
    return prefs.get(id(k));
  };
  const originalPlayed = new Map(lib.games.map((g) => [id(g.key), g.played]));
  const row = (k) => lib.games.find((g) => id(g.key) === id(k)) ?? fail('not_found', 'Jogo não encontrado.');
  const detail = (k) => {
    const g = row(k);
    if (!details[id(k)]) {
      const achievements = g.state === 'ok' ? Array.from({ length: g.total }, (_, i) => ({
        id: `A${i}`, name: `Conquista ${i + 1}`, description: 'Descrição de exemplo para esta conquista.', hidden: false,
        done: i < g.done, unlocked_at: i < g.done ? 1794000000 : null, rarity: Math.max(1, 90 - i * 3), tracked: false, order: 0, note: '',
      })) : [];
      details[id(k)] = { achievements, steam_guides: k.store === 'steam' };
    }
    return details[id(k)];
  };

  const missingOf = (g) => g.total - g.done;
  const column = {
    name: (g) => g.name, store: (g) => g.key.store, progress: (g) => (g.total ? g.done / g.total : null),
    missing: (g) => (g.state === 'ok' ? missingOf(g) : null), hardest: (g) => g.hardest_left?.rarity ?? null,
    playtime: (g) => g.playtime_min, activity: (g) => g.last_activity, pinned: (g) => Number(g.pinned),
  };
  const compare = (get, dir) => (a, b) => {
    const [x, y] = [get(a), get(b)];
    if (x === null || y === null) return (x === null) - (y === null);
    return (typeof x === 'string' ? x.localeCompare(y, 'pt-BR') : x - y) * (dir === 'desc' ? -1 : 1);
  };
  const closestSort = (a, b) => (a.state !== 'ok') - (b.state !== 'ok') || (missingOf(a) === 0) - (missingOf(b) === 0)
    || missingOf(a) - missingOf(b) || (b.hardest_left?.rarity ?? 101) - (a.hardest_left?.rarity ?? 101);

  function library() {
    for (const g of lib.games) g.tracked = details[id(g.key)]?.achievements.filter((a) => a.tracked && !a.done).length ?? g.tracked;
    const [col, dir] = lib.view.sort.split('_');
    const games = [...lib.games].sort(lib.view.sort === 'closest' ? closestSort : compare(column[col], dir));
    const incomplete = games.filter((g) => !g.hidden && g.state === 'ok' && g.done < g.total);
    const recent = dados === 'semcaca' ? [] : incomplete.filter((g) => !g.pinned && g.playing);
    const tracked = Object.entries(details).flatMap(([k, d]) => {
      const g = lib.games.find((x) => id(x.key) === k);
      return g ? d.achievements.filter((a) => a.tracked).map((a) => ({ key: g.key, name: g.name, steam_guides: d.steam_guides, achievement: a })) : [];
    }).sort((a, b) => a.name.localeCompare(b.name, 'pt-BR') || a.achievement.order - b.achievement.order);
    return {
      games,
      playing_now: estado === 'vazio' ? [] : [...games.filter((g) => g.pinned && !g.hidden), ...recent].map((g) => g.key),
      closest: incomplete.filter((g) => g.played !== 'no').sort(closestSort).map((g) => g.key),
      tracked,
      accounts: lib.accounts,
      view: lib.view,
    };
  }

  let syncing = estado ? false : fx.sync_status.running;
  let status = { ...fx.sync_status, running: syncing };
  let timer;
  function runSync(store) {
    const stores = store ? [store] : ['steam', 'gog', 'epic'];
    let step = 0;
    syncing = true;
    clearInterval(timer);
    timer = setInterval(() => {
      const s = stores[Math.min(Math.floor(step / 4), stores.length - 1)];
      if (step >= stores.length * 4) {
        clearInterval(timer);
        syncing = false;
        const failed = estado === 'parcial' ? 2 : 0;
        const tail = failed ? ` 4 jogos: 0 sem estatísticas, ${failed} falhas. Última falha: Farol de Sal: falha de rede.` : '';
        status = { running: false, store: null, current: 4, total: 4, failed, label: `${stores.join(', ')}: sincronização concluída.${tail}` };
        emit('sync:done', status);
        return;
      }
      const account = lib.accounts.find((a) => a.store === s);
      if (s === 'epic' && !account.connected) {
        emit('sync:error', account);
        step += 4;
        return;
      }
      status = { running: true, store: s, current: (step % 4) + 1, total: 4, label: 'Farol de Sal', failed: 0 };
      emit('sync:progress', status);
      step++;
    }, 600);
  }
  if (syncing) setTimeout(() => runSync(null), 4000);

  const commands = {
    library_get: library,
    game_get: ({ key }) => {
      if (estado === 'vazio') {
        const game = { ...allGames.find((g) => id(g.key) === id(key)), state: 'no_achievements', done: 0, total: 0, hardest_left: null };
        return { game, prefs: prefsOf(key), steam_guides: false, achievements: [] };
      }
      const d = detail(key);
      const sorts = {
        rarity: (a) => a.rarity, name: (a) => a.name, date: (a) => a.unlocked_at,
      };
      const [col, dir] = lib.view.ach_sort.split('_');
      return { game: row(key), prefs: prefsOf(key), steam_guides: d.steam_guides, achievements: [...d.achievements].sort(compare(sorts[col], dir)) };
    },
    game_prefs_set: ({ key, prefs: change }) => {
      const g = row(key);
      const p = Object.assign(prefsOf(key), change);
      g.pinned = p.playing;
      g.playing = p.playing || (g.playing && !('playing' in change));
      g.hidden = p.hidden;
      g.played = p.played ?? originalPlayed.get(id(key));
      return g;
    },
    achievement_prefs_set: ({ key, achievement, prefs: change }) => {
      const list = detail(key).achievements;
      const a = list.find((x) => x.id === achievement) ?? fail('not_found', 'Conquista não encontrada.');
      if (change.tracked && !a.tracked && change.order === undefined) a.order = Math.max(0, ...list.filter((x) => x.tracked).map((x) => x.order)) + 1;
      return Object.assign(a, change);
    },
    view_set: ({ view }) => Object.assign(lib.view, view),
    sync_start: ({ store }) => { if (syncing || estado === 'ocupado') fail('busy', 'Já há um sync em andamento.'); runSync(store); return null; },
    sync_status: () => status,
    login_submit: async ({ store, text }) => {
      await new Promise((r) => setTimeout(r, 900));
      if (estado === 'ocupado') fail('busy', 'já há um sync ou login em andamento');
      if (text.length < 4) fail('invalid', 'Não reconheci um código nesse texto.');
      return Object.assign(lib.accounts.find((a) => a.store === store), { connected: true, error: null, last_sync: Math.floor(Date.now() / 1000) });
    },
    open_target: ({ target }) => { console.info('open_target', target.kind); return null; },
    cover_fetch: () => false,
    running_game: () => null,
    tips_get: ({ key }) => (key.id === '620' ? (fx.details['steam:620'].achievements.filter((a) => !a.done).slice(0, 1)
      .flatMap((a) => [
        { number: 1, achievement: a.id, text: 'Comece pela ala leste.', author: 'exemplo', up: 12, down: 1, troll: false },
        { number: 2, achievement: a.id, text: 'Desinstale o jogo.', author: 'exemplo2', up: 0, down: 140, troll: true },
      ])) : []),
    overlay_hide: () => null,
  };

  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args = {}) => {
        if (estado === 'carregando') return new Promise(() => {});
        if (estado === 'erro') fail('corrupt', 'prefs.json ilegível: esperava "}" na linha 3.');
        await new Promise((r) => setTimeout(r, 30));
        return structuredClone(await commands[cmd](args));
      },
    },
    event: { listen: async (name, fn) => { (listeners[name] ??= []).push(fn); return () => {}; } },
  };
})();
