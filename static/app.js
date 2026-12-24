'use strict';
let D = null, view = 'dashboard', filter = { q: '', level: '', status: 'active', cell: null, matrix: 'r' };
const $ = id => document.getElementById(id);
const LEVELS = ['Low', 'Medium', 'High', 'Critical'];

// Build DOM nodes; text is always inserted as text, never as HTML
function h(tag, attrs, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const c of kids.flat()) if (c !== null && c !== undefined && c !== false) e.append(c instanceof Node ? c : String(c));
  return e;
}
async function api(url, body, raw) {
  const o = body === undefined ? {} : { method: 'POST', body: raw ? body : JSON.stringify(body), headers: { 'x-grc': '1', 'content-type': raw ? 'application/octet-stream' : 'application/json' } };
  const r = await fetch(url, o);
  const j = await r.json().catch(() => ({ error: r.statusText }));
  if (r.status === 401 && url !== '/api/login') { D = null; loginPage(); }
  if (!r.ok) throw new Error(j.error || r.statusText);
  return j;
}
const level = n => { const s = D.settings; return n >= +s.critical_from ? 'Critical' : n >= +s.high_from ? 'High' : n >= +s.medium_from ? 'Medium' : 'Low'; };
const rscore = r => r.rl * r.ri, iscore = r => r.il * r.ii;
const pill = n => h('span', { class: 'pill ' + level(n) }, `${n} ${level(n)}`);
const openRisk = r => r.status !== 'Closed';
const openAction = a => a.status !== 'Done' && a.status !== 'Cancelled';
const late = d => d && d < D.today;
const can = () => D.me.role === 'admin' || D.me.role === 'owner';
const mine = name => (name || '').toLowerCase() === D.me.username.toLowerCase();
const canEditRisk = r => D.me.role === 'admin' || (D.me.role === 'owner' && mine(r.owner));

function loginPage() {
  $('top').hidden = true; if ($('dlg').open) $('dlg').close();
  const u = h('input', { placeholder: 'User name', autocomplete: 'username', required: true });
  const p = h('input', { placeholder: 'Password', type: 'password', autocomplete: 'current-password', required: true });
  const err = h('div', { class: 'err' });
  $('main').replaceChildren(h('form', { class: 'card login', onsubmit: async e => {
    e.preventDefault();
    try { await api('/api/login', { username: u.value, password: p.value }); await load(); } catch (x) { err.textContent = x.message; }
  } }, h('h2', null, 'GRC Risk Dashboard'), u, p, h('button', { class: 'primary' }, 'Sign in'), err));
}
function passwordForm(forced) {
  const f = (ph, ac) => h('input', { type: 'password', placeholder: ph, autocomplete: ac, required: true });
  const a = f('Current password', 'current-password'), b = f('New password (12+ characters)', 'new-password'), c = f('Repeat new password', 'new-password');
  const err = h('div', { class: 'err' });
  return h('form', { class: 'card login', onsubmit: async e => {
    e.preventDefault();
    if (b.value !== c.value) { err.textContent = 'The new passwords do not match'; return; }
    try { await api('/api/password', { current: a.value, new: b.value }); if ($('dlg').open) $('dlg').close(); await load(); } catch (x) { err.textContent = x.message; }
  } }, h('h2', null, 'Change password'), forced && h('div', { class: 'muted' }, 'Set your own password before continuing.'), a, b, c,
    h('button', { class: 'primary' }, 'Save'), !forced && h('button', { type: 'button', onclick: () => $('dlg').close() }, 'Cancel'), err);
}

async function load() {
  try { D = await api('/api/data'); } catch (x) { if (!D) loginPage(); return; }
  if (D.me.must_change) { $('top').hidden = true; $('main').replaceChildren(passwordForm(true)); return; }
  $('top').hidden = false; $('site').textContent = D.settings.site_name;
  const tabs = [['dashboard', 'Dashboard'], ['risks', 'Risk register'], ['actions', 'Actions'], ['controls', 'Controls'], ['excel', 'Excel']];
  if (D.me.role === 'admin' || D.me.role === 'auditor') tabs.push(['audit', 'Audit log']);
  if (D.me.role === 'admin') tabs.push(['admin', 'Admin']);
  $('nav').replaceChildren(...tabs.map(([k, t]) => h('button', { class: k === view ? 'on' : '', onclick: () => { view = k; load(); } }, t)));
  $('who').replaceChildren(`${D.me.username} (${D.me.role}) `,
    h('button', { class: 'link', onclick: () => { $('dlg').replaceChildren(passwordForm(false)); $('dlg').showModal(); } }, 'Change password'),
    h('button', { class: 'link', onclick: async () => { await api('/api/logout', {}); D = null; loginPage(); } }, 'Sign out'));
  render();
}
function render() { ({ dashboard, risks, actions, controls, excel, audit, admin }[view] || dashboard)(); }

function table(heads, rows, empty) {
  if (!rows.length) return h('div', { class: 'muted' }, empty || 'Nothing to show.');
  return h('table', null, h('thead', null, h('tr', null, heads.map(x => h('th', null, x)))), h('tbody', null, rows));
}
const row = (click, ...cells) => h('tr', { class: click ? 'click' : null, onclick: click, tabindex: click ? 0 : null, onkeydown: click ? e => e.key === 'Enter' && click() : null }, cells.map(c => h('td', null, c)));

function heatmap(list) {
  const m = filter.matrix;
  const head = h('tr', null, h('th', null, 'L \\ I'), [1, 2, 3, 4, 5].map(i => h('th', null, i)));
  const body = [5, 4, 3, 2, 1].map(l => h('tr', null, h('th', null, l), [1, 2, 3, 4, 5].map(i => {
    const n = list.filter(r => r[m + 'l'] === l && r[m + 'i'] === i).length;
    return h('td', { class: level(l * i) }, h('button', { title: `Likelihood ${l}, impact ${i}: ${n} risk(s)`, onclick: () => { filter.cell = [m, l, i]; filter.level = ''; filter.q = ''; filter.status = 'active'; view = 'risks'; load(); } }, n || ''));
  })));
  return h('table', { class: 'heat' }, head, body);
}
function dashboard() {
  const act = D.risks.filter(openRisk), acts = D.actions.filter(openAction);
  const overdue = acts.filter(a => late(a.due)), review = act.filter(r => late(r.review));
  const tile = (n, t, bad) => h('div', { class: 'card tile' + (bad && n ? ' bad' : '') }, h('b', null, n), h('span', null, t));
  const count = x => act.filter(r => level(rscore(r)) === x).length;
  const top = [...act].sort((a, b) => rscore(b) - rscore(a) || iscore(b) - iscore(a)).slice(0, 10);
  const months = [...Array(12)].map((_, i) => { const d = new Date(D.today.slice(0, 7) + '-15T00:00:00Z'); d.setUTCMonth(d.getUTCMonth() - 11 + i); return d.toISOString().slice(0, 7); });
  const trend = months.map(m => [m, D.risks.filter(r => r.identified.startsWith(m)).length, D.risks.filter(r => r.closed.startsWith(m)).length,
    D.risks.filter(r => r.identified.slice(0, 7) <= m && (!r.closed || r.closed.slice(0, 7) > m)).length]);
  const max = Math.max(1, ...trend.map(t => t[3]));
  const csf = D.meta.risks.find(f => f.key === 'csf').options;
  $('main').replaceChildren(
    h('div', { class: 'tiles' }, tile(act.length, 'Open risks'), tile(count('Critical'), 'Critical (residual)', true), tile(count('High'), 'High (residual)', true),
      tile(overdue.length, 'Overdue actions', true), tile(review.length, 'Reviews overdue', true)),
    h('div', { class: 'grid' },
      h('div', { class: 'card' }, h('h3', null, 'Heat map (open risks)'),
        h('div', { class: 'tools' }, [['r', 'Residual'], ['i', 'Inherent']].map(([k, t]) => h('button', { class: filter.matrix === k ? 'primary' : '', onclick: () => { filter.matrix = k; render(); } }, t))), heatmap(act)),
      h('div', { class: 'card' }, h('h3', null, 'Top 10 risks by residual score'), table(['ID', 'Risk', 'Owner', 'Residual'], top.map(r => row(() => riskDialog(r), r.code, r.title, r.owner, pill(rscore(r)))))),
      h('div', { class: 'card' }, h('h3', null, 'Overdue actions'), table(['ID', 'Action', 'Assignee', 'Due'], overdue.sort((a, b) => a.due.localeCompare(b.due)).map(a => row(() => recordDialog('actions', a), a.code, a.title, a.assignee, h('span', { class: 'late' }, a.due))), 'No overdue actions.')),
      h('div', { class: 'card' }, h('h3', null, 'Open risks by NIST CSF function'), table(['Function', ...LEVELS], [...csf, ''].map(f => row(null, f || 'Not classified', ...LEVELS.map(l => act.filter(r => r.csf === f && level(rscore(r)) === l).length || '·'))))),
      h('div', { class: 'card' }, h('h3', null, 'Last 12 months'), table(['Month', 'New', 'Closed', 'Open at month end', ''], trend.map(t => row(null, t[0], t[1], t[2], t[3], h('div', { class: 'bar', style: `width:${Math.round(t[3] / max * 120)}px` }))))),
    ));
}

function search(placeholder, redraw) {
  const i = h('input', { placeholder, value: filter.q, 'aria-label': placeholder, oninput: () => { filter.q = i.value; redraw(); } });
  return i;
}
const select = (label, value, options, onchange) => h('select', { 'aria-label': label, onchange: e => onchange(e.target.value) }, options.map(([v, t]) => h('option', { value: v, selected: v === value }, t)));
const matches = o => !filter.q || Object.values(o).join(' ').toLowerCase().includes(filter.q.toLowerCase());

function risks() {
  const box = h('div', { class: 'card' });
  const draw = () => {
    const list = D.risks.filter(r => matches(r)
      && (filter.status === 'all' || (filter.status === 'active' ? openRisk(r) : !openRisk(r)))
      && (!filter.level || level(rscore(r)) === filter.level)
      && (!filter.cell || (r[filter.cell[0] + 'l'] === filter.cell[1] && r[filter.cell[0] + 'i'] === filter.cell[2])))
      .sort((a, b) => rscore(b) - rscore(a) || a.code.localeCompare(b.code));
    box.replaceChildren(table(['ID', 'Risk', 'Domain', 'Area', 'Owner', 'Inherent', 'Residual', 'Status', 'Review'],
      list.map(r => row(() => riskDialog(r), r.code, r.title, r.domain, r.area, r.owner, pill(iscore(r)), pill(rscore(r)), r.status,
        h('span', { class: openRisk(r) && late(r.review) ? 'late' : '' }, r.review)))));
  };
  draw();
  $('main').replaceChildren(h('div', { class: 'tools' }, h('h2', null, 'Risk register'), search('Search', draw),
    select('Status', filter.status, [['active', 'Open risks'], ['closed', 'Closed'], ['all', 'All']], v => { filter.status = v; draw(); }),
    select('Level', filter.level, [['', 'All levels'], ...LEVELS.map(l => [l, l])], v => { filter.level = v; draw(); }),
    filter.cell && h('button', { onclick: () => { filter.cell = null; render(); } }, `Clear heat map cell L${filter.cell[1]} / I${filter.cell[2]}`),
    can() && h('button', { class: 'primary', onclick: () => recordDialog('risks', null) }, '+ New risk')), box);
}
function actions() {
  const box = h('div', { class: 'card' });
  const draw = () => box.replaceChildren(table(['ID', 'Risk', 'Action', 'Assignee', 'Due', 'Progress', 'Status'],
    D.actions.filter(matches).sort((a, b) => openAction(b) - openAction(a) || (a.due || '9').localeCompare(b.due || '9'))
      .map(a => row(() => recordDialog('actions', a), a.code, a.risk, a.title, a.assignee, h('span', { class: openAction(a) && late(a.due) ? 'late' : '' }, a.due), a.progress + '%', a.status))));
  draw();
  $('main').replaceChildren(h('div', { class: 'tools' }, h('h2', null, 'Action plan'), search('Search', draw), can() && h('button', { class: 'primary', onclick: () => recordDialog('actions', null) }, '+ New action')), box);
}
function controls() {
  const box = h('div', { class: 'card' });
  const draw = () => box.replaceChildren(table(['ID', 'Risk', 'Control', 'Type', 'Effectiveness', 'Last tested'],
    D.controls.filter(matches).map(x => row(() => recordDialog('controls', x), x.code, x.risk, x.title, x.kind, x.effectiveness, x.tested))));
  draw();
  $('main').replaceChildren(h('div', { class: 'tools' }, h('h2', null, 'Controls'), search('Search', draw), can() && h('button', { class: 'primary', onclick: () => recordDialog('controls', null) }, '+ New control')), box);
}

function riskDialog(r) {
  const a = D.actions.filter(x => x.risk === r.code), c = D.controls.filter(x => x.risk === r.code);
  const info = D.meta.risks.filter(f => !['code', 'title', 'il', 'ii', 'rl', 'ri'].includes(f.key) && r[f.key]).map(f => row(null, f.label.replace(' (username)', ''), r[f.key]));
  $('dlg').replaceChildren(
    h('h2', null, `${r.code} · ${r.title}`),
    h('p', null, 'Inherent ', pill(iscore(r)), `  (L${r.il} × I${r.ii})   Residual `, pill(rscore(r)), `  (L${r.rl} × I${r.ri})`),
    h('table', null, info),
    h('h3', null, 'Controls'), table(['ID', 'Control', 'Effectiveness'], c.map(x => row(() => recordDialog('controls', x), x.code, x.title, x.effectiveness)), 'No controls yet.'),
    h('h3', null, 'Actions'), table(['ID', 'Action', 'Assignee', 'Due', 'Status'], a.map(x => row(() => recordDialog('actions', x), x.code, x.title, x.assignee, x.due, x.status)), 'No actions yet.'),
    h('div', { class: 'tools' },
      canEditRisk(r) && h('button', { class: 'primary', onclick: () => recordDialog('risks', r) }, 'Edit risk'),
      canEditRisk(r) && h('button', { onclick: () => recordDialog('controls', null, r.code) }, '+ Control'),
      canEditRisk(r) && h('button', { onclick: () => recordDialog('actions', null, r.code) }, '+ Action'),
      h('button', { onclick: () => $('dlg').close() }, 'Close window')));
  if (!$('dlg').open) $('dlg').showModal();
}

function recordDialog(kind, rec, riskCode) {
  const fields = D.meta[kind], inputs = {};
  const risk = kind === 'risks' ? rec : rec && D.risks.find(r => r.code === rec.risk);
  let editable = f => true;
  if (D.me.role !== 'admin') {
    if (D.me.role !== 'owner') editable = () => false;
    else if (kind === 'risks') editable = f => (!rec || mine(rec.owner)) && f !== 'owner';
    else if (rec && !(risk && mine(risk.owner))) editable = f => kind === 'actions' && mine(rec.assignee) && ['progress', 'status', 'notes'].includes(f);
  }
  const form = h('div', { class: 'form' }, fields.filter(f => f.key !== 'code' && f.key !== 'closed').map(f => {
    let value = rec ? rec[f.key] : ({ status: 'Open', treatment: 'Mitigate', owner: D.me.username, identified: D.today, risk: riskCode || '', progress: 0, effectiveness: 'Not tested' }[f.key] ?? '');
    let input;
    const opts = list => h('select', null, list.map(([v, t]) => h('option', { value: v, selected: String(v) === String(value) }, t)));
    if (f.type === 'choice') input = opts([['', '—'], ...f.options.map(o => [o, o])]);
    else if (f.type === 'score') input = opts([['', '—'], ...[1, 2, 3, 4, 5].map(n => [n, n])]);
    else if (f.key === 'risk') input = opts([['', '—'], ...D.risks.filter(r => canEditRisk(r) || r.code === value).map(r => [r.code, `${r.code} · ${r.title}`])]);
    else if (f.key === 'owner' || f.key === 'assignee') {
      const names = D.people.map(p => [p.username, p.full_name ? `${p.username} (${p.full_name})` : p.username]);
      if (value && !D.people.some(p => p.username === value)) names.push([value, value]);
      input = opts([['', '—'], ...names]);
    }
    else if (['description', 'cause', 'consequence', 'notes', 'evidence'].includes(f.key)) input = h('textarea', null, value);
    else input = h('input', { type: f.type === 'date' ? 'date' : f.type === 'int' ? 'number' : 'text', value, min: f.type === 'int' ? 0 : null, max: f.type === 'int' ? 100 : null });
    if (!editable(f.key)) input.disabled = true;
    inputs[f.key] = input;
    return h('label', { class: input.tagName === 'TEXTAREA' || f.key === 'title' ? 'wide' : '' }, f.label.replace(' (username)', '') + (f.required ? ' *' : ''), input);
  }));
  const err = h('div', { class: 'err' });
  const anyEdit = fields.some(f => f.key !== 'code' && editable(f.key));
  $('dlg').replaceChildren(h('form', { onsubmit: async e => {
    e.preventDefault();
    const body = rec ? { code: rec.code, version: rec.version } : {};
    for (const [k, i] of Object.entries(inputs)) if (!i.disabled) body[k] = i.value;
    try { await api('/api/save/' + kind, body); $('dlg').close(); await load(); } catch (x) { err.textContent = x.message; }
  } }, h('h2', null, (rec ? `${rec.code}` : 'New ' + kind.slice(0, -1))), form, err,
    h('div', { class: 'tools' }, anyEdit && h('button', { class: 'primary' }, 'Save'), h('button', { type: 'button', onclick: () => $('dlg').close() }, anyEdit ? 'Cancel' : 'Close'))));
  if (!$('dlg').open) $('dlg').showModal();
}

function excel() {
  const file = h('input', { type: 'file', accept: '.xlsx' }), out = h('div');
  const run = async apply => {
    if (!file.files[0]) { out.replaceChildren(h('div', { class: 'err' }, 'Choose a .xlsx file first.')); return; }
    try {
      const r = await api('/api/import?apply=' + (apply ? 1 : 0), await file.files[0].arrayBuffer(), true);
      const sum = `${r.created} new, ${r.updated} updated, ${r.unchanged} unchanged`;
      out.replaceChildren(r.errors.length ? h('div', { class: 'err' }, `Nothing was imported. Fix these rows:\n${r.errors.slice(0, 100).join('\n')}`)
        : h('div', { class: 'ok' }, r.applied ? `Imported: ${sum}.` : `Check passed: ${sum}. Press Import to apply.`));
      if (r.applied) D = await api('/api/data');
    } catch (x) { out.replaceChildren(h('div', { class: 'err' }, x.message)); }
  };
  $('main').replaceChildren(h('div', { class: 'card' }, h('h2', null, 'Excel'),
    h('p', null, h('a', { class: 'btn', href: '/api/template.xlsx' }, 'Download template'), ' ', h('a', { class: 'btn', href: '/api/export.xlsx' }, 'Export register')),
    D.me.role === 'admin' && [h('h3', null, 'Import'), h('p', { class: 'muted' }, 'Rows with an existing ID update that record. Nothing is saved if any row has an error.'),
      h('div', { class: 'tools' }, file, h('button', { onclick: () => run(false) }, 'Check file'), h('button', { class: 'primary', onclick: () => run(true) }, 'Import')), out]));
}
async function audit() {
  const box = h('div', { class: 'card' });
  const q = h('input', { placeholder: 'Filter by ID, user or action', onchange: () => draw() });
  const draw = async () => {
    const list = await api('/api/audit?q=' + encodeURIComponent(q.value));
    box.replaceChildren(table(['Time', 'User', 'Action', 'Record', 'Detail'], list.map(a => row(null, a.ts, a.user, a.action, a.ref, a.detail))));
  };
  $('main').replaceChildren(h('div', { class: 'tools' }, h('h2', null, 'Audit log'), q), box);
  await draw();
}
async function admin() {
  const users = await api('/api/users');
  const u = h('input', { placeholder: 'user name' }), n = h('input', { placeholder: 'full name' }), p = h('input', { type: 'password', placeholder: 'temporary password (12+)', autocomplete: 'new-password' });
  const role = h('select', null, ['owner', 'viewer', 'auditor', 'admin'].map(r => h('option', null, r)));
  const active = h('input', { type: 'checkbox', checked: true }), err = h('div', { class: 'err' });
  const s = {};
  for (const k of ['site_name', 'medium_from', 'high_from', 'critical_from']) s[k] = h('input', { value: D.settings[k], type: k === 'site_name' ? 'text' : 'number' });
  const serr = h('div', { class: 'err' });
  $('main').replaceChildren(h('div', { class: 'grid' },
    h('div', { class: 'card' }, h('h2', null, 'Users'), table(['User', 'Name', 'Role', 'Active'], users.map(x => row(() => { u.value = x.username; n.value = x.full_name; role.value = x.role; active.checked = !!x.active; p.value = ''; }, x.username, x.full_name, x.role, x.active ? 'Yes' : 'No'))),
      h('h3', null, 'Add or edit a user'), h('p', { class: 'muted' }, 'Click a row to edit. Leave the password empty to keep it.'),
      h('div', { class: 'tools' }, u, n, role, p, h('label', null, active, ' Active'),
        h('button', { class: 'primary', onclick: async () => { try { await api('/api/users', { username: u.value, full_name: n.value, role: role.value, password: p.value, active: active.checked }); await load(); } catch (x) { err.textContent = x.message; } } }, 'Save user')), err),
    h('div', { class: 'card' }, h('h2', null, 'Settings'),
      h('div', { class: 'form' }, h('label', null, 'Site name', s.site_name), h('label', null, 'Medium from score', s.medium_from), h('label', null, 'High from score', s.high_from), h('label', null, 'Critical from score', s.critical_from)),
      h('p', null, h('button', { class: 'primary', onclick: async () => { try { await api('/api/settings', Object.fromEntries(Object.entries(s).map(([k, i]) => [k, i.value]))); await load(); } catch (x) { serr.textContent = x.message; } } }, 'Save settings')), serr,
      h('p', { class: 'muted' }, 'SQLite ' + D.sqlite))));
}
load();
