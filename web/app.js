'use strict';
const $ = (id) => document.getElementById(id);
const esc = (s) =>
  String(s ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
const token = document.querySelector('meta[name=tyrant]').content;
async function api(name, data = {}) {
  const r = await fetch('/api/' + name, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Tyrant': token },
    body: JSON.stringify(data),
  });
  if (r.status === 403) throw Error('Access expired. Reload Tyrant.');
  const result = await r.json();
  if (!r.ok) throw Error(result.error || 'Request failed');
  return result;
}
let toastTimer;
function toast(text) {
  $('toast').textContent = text;
  $('toast').hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => ($('toast').hidden = true), 4800);
}
let current = null,
  all = [],
  settings = {},
  headings = [],
  listRequest = 0,
  threadRequest = 0;
let rows = [],
  messages = [],
  startAt = 0,
  signature = '',
  lastView = '',
  loadingMore = false;
let frozen = false;
let tops = [],
  workers = [],
  matched = null;
// Shared with goals.js: the visible part of the page ('' until known) and the latest overview.
let mode = '',
  overview = null;
const collapsed = new Set(),
  expanded = new Map(),
  byId = new Map(),
  children = new Map(),
  limits = new Map();
// They outlive a reload, which a restart of Tyrant asks for.
const drafts = {
  get: (id) => sessionStorage.getItem('draft:' + id) || '',
  set: (id, text) => sessionStorage.setItem('draft:' + id, text),
  delete: (id) => sessionStorage.removeItem('draft:' + id),
};
// The session from before a reload, until it is found or the human chose another.
let reopen = sessionStorage.getItem('open');
const PAGE = 200;
const filters = { view: 'all', group: '', label: '', account: '', machine: '' };
const unique = (values) => [...new Set(values)].sort((a, b) => a.localeCompare(b));
const allLabels = () => unique(all.flatMap((s) => s.labels));
const allGroups = () => unique(all.map((s) => s.group).filter(Boolean));
const canonical = (text, options) =>
  options.find((a) => a.toLowerCase() === text.trim().toLowerCase()) || text.trim();
const chips = (s, showGroup = false) =>
  '<span class="chips">' +
  (showGroup ? '<span class="chip folder">' + esc(s.group || 'Ungrouped') + '</span>' : '') +
  s.labels.map((t) => '<span class="chip">' + esc(t) + '</span>').join('') +
  '</span>';
const time = (t) => (/^\d+$/.test(t) ? Number(t) : Date.parse(t) || 0);
const fullDate = (t) => (time(t) ? new Date(time(t)).toLocaleString() : '');
function age(t) {
  const m = Math.max(0, (Date.now() - time(t)) / 60000);
  if (m < 1) return 'now';
  if (m < 60) return Math.floor(m) + 'm';
  if (m < 1440) return Math.floor(m / 60) + 'h';
  if (m < 7 * 1440) return Math.floor(m / 1440) + 'd';
  return new Date(time(t)).toLocaleDateString(undefined, {
    day: 'numeric',
    month: 'short',
    year: new Date(time(t)).getFullYear() !== new Date().getFullYear() ? '2-digit' : undefined,
  });
}
function profileName(p) {
  if (!p) return 'default';
  const name = p.split('/').filter(Boolean).at(-1) || p;
  return name.replace(/^\.(claude-?)?/, '') || name;
}
const shownProfile = (s) => (settings.profiles.length > 1 ? s.profileName : '');
function normalize(s) {
  const org = { name: '', group: '', labels: [], pinned: false, ...s.org };
  const profile = s.agent === 'Claude Code' ? profileName(s.profile) : '';
  return {
    ...s,
    ...org,
    org,
    original: s.title,
    title: org.name || s.title,
    host: s.machine,
    profileName: profile,
    profileGroup: profile ? 'Claude Code · ' + profile : s.agent,
    project: s.cwd.split('/').filter(Boolean).at(-1) || 'No project',
    when: Math.max(time(s.updated), time(s.activity)),
    state: s.status === 'Started' ? 'Last seen working' : s.status,
  };
}
const isLive = (s) => ['Running', 'Needs you', 'Starting', 'Idle', 'Open', 'Ready'].includes(s.state);
function tone(s) {
  if (s.state === 'Needs you') return 's0';
  if (['Running', 'Starting'].includes(s.state)) return 's1';
  if (['Ready', 'Idle', 'Open'].includes(s.state)) return 's2';
  return ['Offline', 'Failed', 'Disconnected', 'Interrupted'].includes(s.state) ? 's4' : 's3';
}
/** Whether a state says something about now. What is over is only history. */
const telling = (s) => s.state && tone(s) !== 's3';
const DOTS =
  '<svg aria-hidden="true" width="18" height="18" viewBox="0 0 18 18" fill="currentColor"><circle cx="3.5" cy="9" r="1.5"/><circle cx="9" cy="9" r="1.5"/><circle cx="14.5" cy="9" r="1.5"/></svg>';
/* Menus. They close once something was chosen, and the keyboard goes on from their button. */
document.addEventListener(
  'click',
  (e) => {
    for (const menu of document.querySelectorAll('.menu[open]')) {
      const chosen = menu.contains(e.target) && e.target.closest('.menuBody :is(button, a)');
      if (menu.contains(e.target) && !chosen) continue;
      if (chosen) menu.querySelector('summary').focus({ preventScroll: true });
      menu.open = false;
    }
  },
  true,
);
document.addEventListener(
  'keydown',
  (e) => {
    const menu = document.querySelector('.menu[open]');
    if (!menu || e.isComposing) return;
    const items = [...menu.querySelectorAll('.menuBody :is(button, a)')].filter((b) => b.offsetParent),
      step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (e.key === 'Escape') {
      menu.querySelector('summary').focus({ preventScroll: true });
      menu.open = false;
    } else if (step && menu.contains(document.activeElement))
      items.at((items.indexOf(document.activeElement) + step + (step < 0 && !items.includes(document.activeElement))) % items.length).focus();
    else return;
    e.preventDefault();
    e.stopPropagation();
  },
  true,
);
// Replace markup only when it changed, keeping the scroll position and keyboard focus.
function paint(box, html) {
  if (box._html === html) return;
  const top = box.scrollTop,
    open = !!box.querySelector('.menu[open]'),
    key = box.contains(document.activeElement) ? document.activeElement.dataset.key : '';
  box.innerHTML = html;
  box._html = html;
  box.scrollTop = top;
  if (open) box.querySelector('.menu')?.setAttribute('open', '');
  if (key) box.querySelector('[data-key="' + CSS.escape(key) + '"]')?.focus({ preventScroll: true });
}
const parentOf = (s) => (s.parent ? byId.get([s.host, s.agent, s.parent].join(':')) : undefined);
// Deeper descendants are listed under the top-level session. A parent cycle hides nothing.
function topOf(s) {
  const seen = new Set([s]);
  let top = s;
  for (let next = parentOf(top); next; next = parentOf(top)) {
    if (seen.has(next)) return s;
    seen.add(next);
    top = next;
  }
  return top;
}
const childrenOf = (s) => children.get(s.id) || [];
const isMatch = (s) => !matched || matched.has(s.id);
const isExpanded = (s) => expanded.get(s.id) ?? (!!matched && childrenOf(s).some(isMatch));
function setSessions(items) {
  all = items;
  tops = [];
  workers = [];
  byId.clear();
  children.clear();
  for (const s of all) byId.set(s.id, s);
  for (const s of all) {
    const top = topOf(s);
    if (top === s) (s.goal ? workers : tops).push(s);
    else children.set(top.id, [...childrenOf(top), s]);
  }
  for (const kids of children.values()) kids.sort((a, b) => b.when - a.when);
}
const views = {
  all: ['All sessions', () => true],
  waiting: ['Needs you', (s) => s.state === 'Needs you'],
  live: ['Live', isLive],
  pinned: ['Pinned', (s) => s.pinned],
  managed: ['Managed', (s) => !!s.managed],
  workers: ['Goal workers', (s) => !!s.goal],
};
const tests = {
  view: (s, v) => views[v][1](s),
  group: (s, v) => (s.group || 'Ungrouped') === v,
  label: (s, v) => s.labels.includes(v),
  account: (s, v) => s.profileGroup === v,
  machine: (s, v) => s.host === v,
};
const matches = (s) => Object.entries(filters).every(([kind, v]) => !v || tests[kind](s, v));
const activeFilters = () =>
  Object.entries(filters).filter(([kind, v]) => v && !(kind === 'view' && v === 'all')).length;
function railButton(kind, value, label = value, note = '') {
  const count = (value === 'workers' && kind === 'view' ? workers : tops).filter((s) => tests[kind](s, value)).length;
  return (
    '<button class="' +
    (kind === 'label' ? 'labelChip' : 'item') +
    '" data-' +
    kind +
    '="' +
    esc(value) +
    '" title="' +
    esc(label) +
    '" data-key="' +
    esc(kind + ':' + value) +
    '" aria-pressed="' +
    (filters[kind] === value) +
    '"><span class="name">' +
    esc(label) +
    '</span>' +
    (note ? '<span class="note">' + esc(note) + '</span>' : '') +
    (kind === 'label' ? '' : '<span class="count">' + count + '</span>') +
    '</button>'
  );
}
function rail() {
  const peers = Object.entries(settings.peers || {});
  const machines = ['Local', ...peers.map(([name]) => name)];
  const values = {
    group: [...unique(tops.map((s) => s.group).filter(Boolean)), 'Ungrouped'],
    label: unique(tops.flatMap((s) => s.labels)),
    account: unique(tops.map((s) => s.profileGroup)),
    machine: peers.length ? machines : [],
  };
  for (const [kind, items] of Object.entries(values))
    if (!items.includes(filters[kind])) filters[kind] = '';
  const section = (title, items, box = 'items') =>
    items.length
      ? '<div class="railSection"><h2 class="cap">' +
        title +
        '</h2><div class="' +
        box +
        '">' +
        items.join('') +
        '</div></div>'
      : '';
  const active = activeFilters();
  paint(
    $('railBody'),
    '<div class="items views">' +
      Object.entries(views)
        .map(([value, [label]]) => railButton('view', value, label))
        .join('') +
      '</div>' +
      section(
        'Groups',
        values.group.map((v) => railButton('group', v)),
      ) +
      section(
        'Labels',
        values.label.map((v) => railButton('label', v)),
        'labelChips',
      ) +
      section(
        'Accounts',
        values.account.map((v) => railButton('account', v)),
      ) +
      section(
        'Machines',
        values.machine.map((v) =>
          railButton('machine', v, v, v === 'Local' ? '' : settings.peers[v] ? 'online' : 'offline'),
        ),
      ) +
      (active ? '<button id="clearFilters" data-key="clear">Clear filters</button>' : ''),
  );
  $('filters').classList.toggle('on', active > 0);
  $('viewName').textContent =
    Object.entries(filters)
      .filter(([kind, v]) => v && kind !== 'view')
      .map(([, v]) => v)
      .join(' · ') || views[filters.view][0];
  $('viewTitle').hidden = !active && !matched && !settings.scanning;
}
function category(s) {
  switch ($('by').value) {
    case 'recent':
      return s.pinned
        ? 'Pinned'
        : s.state === 'Needs you'
          ? 'Needs you'
          : isLive(s)
            ? 'Live'
            : 'Recent';
    case 'group':
      return s.group || 'Ungrouped';
    default:
      return s[$('by').value] || 'Unknown';
  }
}
function resetFilters() {
  $('query').value = '';
  Object.assign(filters, { view: 'all', group: '', label: '', account: '', machine: '' });
  collapsed.clear();
}
function kidsMarkup(s) {
  const kids = childrenOf(s);
  if (!kids.length) return '';
  const running = kids.filter(isLive).length,
    open = isExpanded(s);
  return (
    '<button class="kids-toggle" data-kids="' +
    esc(s.id) +
    '" data-key="' +
    esc('kids:' + s.id) +
    '" aria-expanded="' +
    open +
    '"><svg class="chevron" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10"><path d="M3.5 2l3 3-3 3"/></svg>' +
    kids.length +
    (kids.length === 1 ? ' subagent' : ' subagents') +
    (running ? ' · ' + running + ' running' : '') +
    '</button>' +
    (open
      ? '<div class="kids">' +
        kids
          .map(
            (k) =>
              '<button class="kid ' +
              (current?.id === k.id ? 'selected' : '') +
              '" data-id="' +
              esc(k.id) +
              '" data-key="' +
              esc('row:' + k.id) +
              '" aria-pressed="' +
              (current?.id === k.id) +
              '" title="' +
              esc(k.title) +
              '"><span class="dot ' +
              tone(k) +
              '"></span><span class="name">' +
              esc(k.title) +
              '</span><small>' +
              esc(k.state + ' · ' + age(k.when)) +
              '</small></button>',
          )
          .join('') +
        '</div>'
      : '')
  );
}
function rowMarkup(s) {
  const selected = current?.id === s.id;
  return (
    '<div class="item-row' +
    (selected ? ' on' : '') +
    '"><button class="agent ' +
    (selected ? 'selected' : '') +
    '" data-id="' +
    esc(s.id) +
    '" data-key="' +
    esc('row:' + s.id) +
    '" aria-pressed="' +
    selected +
    '" title="' +
    esc(s.title) +
    '"><span class="dot ' +
    (telling(s) ? tone(s) : '') +
    '"></span><span class="sessionText"><strong>' +
    esc(s.title) +
    '</strong><span class="sub">' +
    [
      telling(s) && s.state,
      (s.child || s.parent) && 'Subagent',
      s.project,
      s.agent,
      shownProfile(s),
      s.host !== 'Local' && s.host,
    ]
      .filter(Boolean)
      .map(esc)
      .join(' · ') +
    '</span>' +
    chips(s, $('by').value !== 'group' && !!s.group) +
    '</span><small>' +
    (s.pinned ? '<span class="pin" role="img" aria-label="Pinned">★</span>' : '') +
    esc(age(s.when)) +
    '</small></button>' +
    kidsMarkup(s) +
    '</div>'
  );
}
function list() {
  rows = (filters.view === 'workers' ? workers : tops)
    .filter((s) => matches(s) && (isMatch(s) || childrenOf(s).some(isMatch)))
    .sort(
      (a, b) =>
        Number(b.pinned) - Number(a.pinned) ||
        Number(b.state === 'Needs you') - Number(a.state === 'Needs you') ||
        Number(isLive(b)) - Number(isLive(a)) ||
        b.when - a.when,
    );
  const grouped = new Map();
  for (const s of rows) {
    const name = category(s);
    if (!grouped.has(name)) grouped.set(name, []);
    grouped.get(name).push(s);
  }
  headings = [...grouped.keys()];
  let html = '';
  headings.forEach((label, i) => {
    const results = grouped.get(label);
    html +=
      '<button class="group" data-heading="' +
      i +
      '" data-key="' +
      esc('heading:' + label) +
      '" aria-expanded="' +
      !collapsed.has(label) +
      '"><svg class="chevron" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10"><path d="M3.5 2l3 3-3 3"/></svg><span class="name">' +
      esc(label) +
      '</span></button>';
    if (collapsed.has(label)) return;
    const limit = limits.get(label) || PAGE;
    html += results.slice(0, limit).map(rowMarkup).join('');
    if (results.length > limit)
      html +=
        '<button class="more" data-more="' +
        i +
        '" data-key="' +
        esc('more:' + label) +
        '">Show ' +
        Math.min(PAGE, results.length - limit) +
        ' more</button>';
  });
  $('shown').textContent = settings.scanning ? 'Indexing…' : rows.length;
  paint(
    $('list'),
    html ||
      '<div class="empty">' +
        (settings.scanning
          ? 'Reading local history…'
          : 'No matching sessions<br><button id="clear">Clear filters</button>') +
        '</div>',
  );
}
// Goal workers in progress, then the machines.
function connected() {
  const running = overview?.running ?? 0,
    wrong = [
      ...(overview ? troubles(overview) : []),
      ...Object.entries(settings.peers || {}).flatMap(([name, up]) => (up ? [] : name + ' offline')),
      ...(settings.warnings || []),
    ];
  const indexing = settings.scanning && mode === 'sessions',
    more = [wrong.length > 1 ? wrong.length + ' problems' : wrong[0], settings.readOnly && 'read only'].filter(Boolean);
  // A phone has room for the number only.
  paint(
    $('connection'),
    indexing ? 'Indexing…' : running + '<span> running' + more.map((text) => ' · ' + esc(text)).join('') + '</span>',
  );
  $('connection').title = ['Machines and accounts', ...wrong].join('\n');
  $('connection').className = 'bare ' + (wrong.length ? 'ok warn' : running ? 'ok busy' : 'ok');
}
function disconnected() {
  paint($('connection'), 'Offline<span> · retrying</span>');
  $('connection').className = 'bare fail';
}
async function refresh(wanted, manual = false) {
  const serial = ++listRequest;
  const query = $('query').value.trim();
  try {
    const [result, everything] = await Promise.all([
      api('sessions', { search: query }),
      query ? api('sessions', { search: '' }) : null,
    ]);
    if (serial !== listRequest || query !== $('query').value.trim()) return;
    settings = result;
    matched = query ? new Set(result.sessions.map((s) => s.id)) : null;
    setSessions((everything || result).sessions.map(normalize));
    $('rex').hidden = !result.rex;
    $('newMenu').hidden = result.readOnly;
    connected();
    rail();
    list();
    const wantedRow = byId.get(wanted || (byId.has(reopen) ? reopen : current?.id));
    if (!result.scanning) reopen = '';
    const first = rows[0] && !isMatch(rows[0]) ? childrenOf(rows[0]).find(isMatch) : rows[0];
    const active = wantedRow && rows.includes(topOf(wantedRow)) ? wantedRow : first;
    if (!active) {
      current = null;
      threadRequest++;
      lastView = '';
      loadingMore = false;
      closeUsage();
      $('detail').innerHTML =
        '<div class="empty" id="emptyDetail"><button class="back" id="back">‹ All</button><h2>' +
        (result.scanning
          ? 'Indexing your sessions…'
          : all.length
            ? 'No matching sessions'
            : 'No conversations yet') +
        '</h2>' +
        (result.scanning
          ? ''
          : all.length
            ? 'Try clearing the search or changing your filters.'
            : 'Open a local coding agent or start a new session here.') +
        '</div>';
      return;
    }
    const changed = current?.id !== active.id;
    const refreshTranscript =
      changed ||
      active.managed ||
      current.managed ||
      active.updated !== current.updated ||
      active.count !== current.count ||
      !signature;
    current = active;
    if (changed || manual) {
      select(active);
    } else {
      header();
      if (refreshTranscript) await loadThread(false);
    }
  } catch (e) {
    disconnected();
    if (manual) toast(e.message);
  }
}
function select(s) {
  current = s;
  if (!settings.scanning) sessionStorage.setItem('open', s.id);
  messages = [];
  startAt = 0;
  lastView = '';
  signature = '';
  $('detail').innerHTML =
    '<div class="top" id="top"></div><div class="feed" id="feed"><button id="earlier" hidden>Load earlier messages</button><div id="entries" aria-live="off"></div><div id="liveAnswer"></div></div><footer id="composer"></footer>';
  const top = topOf(s);
  if (top !== s) {
    expanded.set(top.id, true);
    collapsed.delete(category(top));
  }
  header();
  list();
  loadThread(true);
  if (!$('usagePanel').hidden) showDetails(s);
}
function header() {
  const s = current,
    parent = topOf(s) === s ? null : parentOf(s),
    showingUsage = !$('usagePanel').hidden;
  paint(
    $('top'),
    '<button class="back bare" id="back" data-key="back">‹ All</button>' +
      (parent
        ? '<div class="lineage"><span>Subagent of</span> <button id="parent" data-key="parent">' +
          esc(parent.title) +
          '</button></div>'
        : '') +
      (s.goal
        ? '<a class="goalLink" data-key="goal" href="#/goal/' +
          esc(s.goal) +
          '/' +
          s.task +
          '">‹ ' +
          esc((overview?.goals.find((g) => g.id === s.goal)?.title || s.goal) + ' #' + s.task) +
          '</a>'
        : '') +
      '<div class="spread"><h1>' +
      esc(s.title) +
      '</h1><details class="menu" id="sessionMenu"><summary data-key="menu" aria-label="More actions">' +
      DOTS +
      '</summary><div class="menuBody"><button id="pin" data-key="pin">' +
      (s.pinned ? 'Unpin' : 'Pin') +
      '</button><button id="organize" data-key="organize">Organize</button><button id="details" data-key="details" aria-controls="usagePanel" aria-pressed="' +
      showingUsage +
      '">Account and usage</button>' +
      (s.managed && !settings.readOnly && !['Starting', 'Running', 'Needs you'].includes(s.state)
        ? '<button id="forget" data-key="forget" title="Its history stays">Stop managing</button>'
        : '') +
      '</div></details></div><div class="meta">' +
      (telling(s) ? '<span class="pill ' + tone(s) + '">' + esc(s.state) + '</span>' : '') +
      '<span title="' +
      esc(s.cwd || s.native) +
      '">' +
      esc([s.project, s.agent, s.model, shownProfile(s), s.host !== 'Local' && s.host].filter(Boolean).join(' · ')) +
      '</span></div>' +
      chips(s, !!s.group),
  );
}
function rich(text, q = $('query').value.trim()) {
  const mark = (str) =>
    q && q.length <= 120
      ? str
          .split(new RegExp('(' + q.replace(/[.*+?^$()|[\]\\]/g, '\\$&') + ')', 'ig'))
          .map((v, i) => (i % 2 ? '<mark>' + esc(v) + '</mark>' : esc(v)))
          .join('')
      : esc(str);
  return text
    .split(/\x60\x60\x60/)
    .map((part, i) => {
      if (i % 2) return '<pre>' + mark(part.replace(/^[\w+.-]*\n/, '').trimEnd()) + '</pre>';
      return mark(part)
        .replace(/^\x23{1,4} (.+)$/gm, '<strong class="heading">$1</strong>')
        .replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>')
        .replace(/\x60([^\x60\n]+)\x60/g, '<code>$1</code>');
    })
    .join('');
}
function renderMessages() {
  $('entries').innerHTML = messages
    .map(
      (m, i) =>
        '<article class="entry ' +
        (m.role === 'user' ? 'user' : '') +
        '"><div class="spread"><strong>' +
        (m.role === 'user' ? 'You' : esc(current.agent)) +
        '</strong><div class="row"><span class="record">' +
        esc(fullDate(m.at)) +
        '</span><button class="copy" data-copy="' +
        i +
        '">Copy</button></div></div><div class="text">' +
        rich(m.text) +
        '</div></article>',
    )
    .join('');
  $('earlier').hidden = !startAt;
  $('earlier').textContent = 'Load earlier messages (' + startAt + ')';
}
async function loadThread(initial, earlier = false) {
  if (loadingMore && !initial) return;
  const id = current.id,
    serial = ++threadRequest;
  loadingMore = earlier;
  try {
    const query = $('query').value.trim().toLowerCase();
    const t = await api('thread', {
      id,
      before: earlier ? startAt : undefined,
      limit: query ? 500 : 60,
    });
    if (serial !== threadRequest || id !== current?.id) return;
    const feed = $('feed'),
      height = feed.scrollHeight;
    const bottom = height - feed.scrollTop - feed.clientHeight < 75;
    const stamp = JSON.stringify([t.count, t.messages.at(-1), query, current.updated]);
    if (initial || earlier || stamp !== signature) {
      if (earlier) messages = [...t.messages, ...messages];
      else if (!initial && startAt < t.start && startAt + messages.length >= t.start)
        messages = [...messages.slice(0, t.start - startAt), ...t.messages];
      else {
        messages = t.messages;
        startAt = t.start;
      }
      if (earlier) startAt = t.start;
      else signature = stamp;
      renderMessages();
    }
    const preview = t.output && messages.at(-1)?.text !== t.output ? t.output : '';
    $('liveAnswer').textContent = preview;
    if (t.version == null || t.version === current.version) composer(t);
    if (earlier) feed.scrollTop += feed.scrollHeight - height;
    else if (initial && query && feed.querySelector('mark'))
      feed.querySelector('mark').scrollIntoView({ block: 'center' });
    else if (initial || bottom) feed.scrollTop = feed.scrollHeight;
  } catch (e) {
    if (serial === threadRequest) toast(e.message);
  } finally {
    if (serial === threadRequest) loadingMore = false;
  }
}

function composer(t) {
  const s = current;
  const key = JSON.stringify([s.id, s.version, s.state, s.busy, t.approval, t.error]);
  if (lastView === key) return;
  lastView = key;
  let html = '';
  if (t.approval) {
    html =
      '<div class="prompt"><strong>Allow this action once?</strong><p>' +
      esc(t.approval.reason || 'Review the requested access.') +
      '</p><code>' +
      esc(t.approval.detail) +
      '</code><span class="path">' +
      esc(t.approval.cwd || s.cwd) +
      '</span><div class="row"><button data-action="accept" class="primary">Allow once</button><button data-action="decline">Deny</button></div></div>';
  } else if (s.managed && s.state === 'Open elsewhere') {
    html =
      '<div class="prompt"><p>' +
      esc(t.error) +
      '</p><div class="row"><button data-action="take">Use it here anyway</button></div></div>';
  } else if (
    s.queue ||
    (s.managed &&
      !s.busy &&
      (['Ready', 'Interrupted'].includes(s.state) || (s.state === 'Running' && s.agent === 'Codex')))
  ) {
    const action = s.queue ? 'queue' : s.state === 'Running' ? 'steer' : 'send';
    const note = s.queue
      ? 'Queues for the next turn. A closed thread will stay closed. Avoid secrets in CLI arguments.'
      : action === 'steer'
        ? 'Adds instructions to this running turn.'
        : '';
    html =
      '<div class="box"><textarea id="prompt" rows="1" aria-label="Prompt" placeholder="Message ' +
      esc(s.agent) +
      '…">' +
      esc(drafts.get(s.id)) +
      '</textarea><div class="row">' +
      (action === 'steer'
        ? '<button class="buttonDanger" data-action="interrupt">Interrupt</button>'
        : '') +
      '<button class="primary" data-action="' +
      action +
      '">' +
      { send: 'Send', steer: 'Steer', queue: 'Queue' }[action] +
      '</button></div></div>' +
      (note ? '<p id="composeNote">' + note + '</p>' : '');
  } else {
    const note =
      s.managed && s.busy
        ? 'Waiting for the agent…'
        : s.state === 'Offline'
          ? 'Offline · Last available transcript'
          : s.host !== 'Local'
            ? 'Remote history · Read only'
            : s.agent === 'Gemini CLI' && s.prompt_log
              ? 'Partial Gemini history · Some prompts have no saved reply'
              : settings.readOnly
                ? 'Read-only mode'
                : 'Transcript only · Continue in the original agent';
    html = '<div class="notice">' + note + '</div>';
  }
  $('composer').innerHTML =
    html +
    (s.truncated ? '<small class="truncated">Long messages shortened for display.</small>' : '') +
    (t.error && s.state !== 'Open elsewhere' ? '<p class="error">' + esc(t.error) + '</p>' : '');
  for (const button of $('composer').querySelectorAll('[data-action]')) {
    button.disabled = frozen;
    button.onclick = () => control(s, button.dataset.action);
  }
  if ($('prompt')) $('prompt').oninput = (e) => drafts.set(s.id, e.target.value);
}
async function control(s, action) {
  if (frozen || s.id !== current?.id) return;
  const prompt = drafts.get(s.id);
  if (['queue', 'steer', 'send'].includes(action) && !prompt.trim()) {
    $('prompt')?.focus();
    return;
  }
  if (action === 'forget' && !confirm('Stop managing ' + s.title + '? Its history stays.')) return;
  if (action === 'interrupt' && !confirm('Interrupt the current turn in ' + s.title + '?')) return;
  if (
    action === 'queue' &&
    !confirm(
      'Queue this prompt for the Codex thread “' +
        s.title +
        '” on ' +
        s.host +
        '?\n\n' +
        s.native +
        '\n\nThis uses your CLI account when the prompt runs.',
    )
  )
    return;
  frozen = true;
  $('composer')
    .querySelectorAll('button')
    .forEach((b) => (b.disabled = true));
  try {
    const result = await api('action', {
      action,
      id: s.id,
      native: s.native,
      version: s.version,
      prompt,
      request: crypto.randomUUID(),
    });
    if (['queue', 'steer', 'send'].includes(action) && drafts.get(s.id) === prompt) {
      drafts.delete(s.id);
      if (current?.id === s.id && $('prompt')) $('prompt').value = '';
    }
    toast(result.queued ? 'Queued · execution has not been confirmed' : 'Request sent');
  } catch (e) {
    toast(e.message);
  } finally {
    frozen = false;
    lastView = '';
    await refresh();
  }
}
function choices() {
  const groups = allGroups(),
    labels = allLabels();
  const active = readLabels();
  for (const [id, values] of [
    ['groupChoices', ['', ...groups]],
    ['labelChoices', labels],
  ]) {
    const box = $(id);
    if (!box.childElementCount)
      values.forEach((v) => {
        const b = document.createElement('button');
        b.type = 'button';
        b.textContent = v || 'Ungrouped';
        b.onclick = () => {
          if (id === 'groupChoices') $('groupName').value = v;
          else {
            const a = readLabels();
            $('labels').value = (a.includes(v) ? a.filter((x) => x !== v) : [...a, v]).join(', ');
          }
          choices();
        };
        box.append(b);
      });
    Array.from(box.children).forEach((b, i) =>
      b.setAttribute(
        'aria-pressed',
        id === 'groupChoices'
          ? canonical($('groupName').value, groups) === values[i]
          : active.includes(values[i]),
      ),
    );
  }
}
function readLabels() {
  const out = [];
  for (const raw of $('labels').value.split(',')) {
    const value = canonical(raw, [...allLabels(), ...out]);
    if (value && !out.includes(value)) out.push(value);
  }
  return out;
}
function openEditor() {
  $('editError').textContent = '';
  $('rename').value = current.name;
  $('rename').placeholder = current.original;
  $('groupName').value = current.group;
  $('labels').value = current.labels.join(', ');
  $('groupChoices').replaceChildren();
  $('labelChoices').replaceChildren();
  choices();
  $('organizer').showModal();
}
$('groupName').oninput = $('labels').oninput = choices;
$('cancelEdit').onclick = () => $('organizer').close();

async function organize(s, org) {
  const saved = await api('organize', { id: s.id, org });
  Object.assign(s, saved, { title: saved.name || s.original, org: saved });
  const top = topOf(s);
  collapsed.delete(category(top));
  if (!matches(top) || $('query').value) resetFilters();
  await refresh(s.id);
  document.querySelector('#list .selected')?.scrollIntoView({ block: 'nearest' });
}
let editing;
$('organizeForm').onsubmit = async (e) => {
  e.preventDefault();
  try {
    await organize(editing, {
      name: $('rename').value.trim(),
      group: canonical($('groupName').value, allGroups()),
      labels: readLabels(),
      pinned: editing.pinned,
    });
    $('organizer').close();
  } catch (err) {
    $('editError').textContent = err.message;
  }
};
$('list').onclick = (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.id === 'clear') {
    resetFilters();
    refresh();
    return;
  }
  if (b.dataset.heading !== undefined) {
    const name = headings[Number(b.dataset.heading)];
    if (collapsed.has(name)) collapsed.delete(name);
    else collapsed.add(name);
    list();
    return;
  }
  if (b.dataset.more !== undefined) {
    const name = headings[Number(b.dataset.more)];
    limits.set(name, (limits.get(name) || PAGE) + PAGE);
    list();
    return;
  }
  if (b.dataset.kids !== undefined) {
    const s = byId.get(b.dataset.kids);
    expanded.set(s.id, !isExpanded(s));
    list();
    return;
  }
  if (b.dataset.id !== undefined) {
    reopen = '';
    select(byId.get(b.dataset.id));
    document.body.classList.add('detail');
  }
};
$('railBody').onclick = (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.id === 'clearFilters') resetFilters();
  else {
    const kind = Object.keys(filters).find((k) => b.dataset[k] !== undefined),
      value = b.dataset[kind];
    filters[kind] = kind !== 'view' && filters[kind] === value ? '' : value;
    collapsed.clear();
  }
  rail();
  list();
  refresh();
};
$('detail').onclick = async (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  try {
    if (b.dataset.copy !== undefined) {
      await navigator.clipboard.writeText(messages[Number(b.dataset.copy)].text);
      toast('Message copied');
    }
    if (b.id === 'details') {
      toggleUsage();
      return;
    }
    if (b.id === 'parent') select(parentOf(current));
    if (b.id === 'organize') {
      editing = current;
      openEditor();
    }
    if (b.id === 'forget') await control(current, 'forget');
    if (b.id === 'pin') await organize(current, { ...current.org, pinned: !current.pinned });
    if (b.id === 'earlier') loadThread(false, true);
    if (b.id === 'back') document.body.classList.remove('detail');
  } catch (err) {
    toast(err.message);
  }
};
let timer;
$('query').oninput = () => {
  clearTimeout(timer);
  collapsed.clear();
  // A new search may reveal matching subagents again.
  for (const [id, open] of expanded) if (!open) expanded.delete(id);
  timer = setTimeout(() => refresh(null, true), 180);
};
$('by').onchange = () => {
  collapsed.clear();
  refresh();
};
$('shortcut').textContent = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘K' : 'Ctrl K';
const usageSheet = matchMedia('(max-width: 1199px)');
function toggleRail(open) {
  document.body.classList.toggle('filters', open);
  $('filters').setAttribute('aria-expanded', open);
  $(open ? 'closeRail' : 'filters').focus();
}
$('filters').onclick = () => toggleRail(true);
$('closeRail').onclick = () => toggleRail(false);
document.addEventListener('click', (e) => {
  if (document.body.classList.contains('filters') && e.target.isConnected && !e.target.closest('#rail, #filters'))
    toggleRail(false);
});
document.addEventListener('keydown', (e) => {
  if ((e.metaKey || e.ctrlKey) && e.key === 'k' && !document.querySelector('dialog[open]')) {
    e.preventDefault();
    go('#/sessions');
    document.body.classList.remove('detail');
    // Sheets would cover the search box.
    if (document.body.classList.contains('filters')) toggleRail(false);
    if (usageSheet.matches) closeUsage();
    $('query').focus();
    $('query').select();
  }
  if (e.key !== 'Escape' || e.isComposing || document.querySelector('dialog[open]')) return;
  if (document.body.classList.contains('filters')) toggleRail(false);
  else closeUsage();
});
for (const close of document.querySelectorAll('[data-close]'))
  close.onclick = () => close.closest('dialog').close();
function access() {
  const claude = $('agent').value === 'Claude Code';
  $('writeField').hidden = claude;
  $('profileField').hidden = !claude || settings.profiles.length < 2;
  $('access').textContent = claude
    ? 'Plan mode. Permission prompts are denied automatically.'
    : $('write').checked
      ? 'Codex can modify files in this workspace. Review additional permission requests in Tyrant.'
      : 'Read-only sandbox. Review any requests for additional access in Tyrant.';
}
$('agent').onchange = $('write').onchange = access;
const defaultFolder = () =>
  current?.host === 'Local' &&
  (current.cwd === settings.root || current.cwd.startsWith(settings.root + '/'))
    ? current.cwd
    : settings.root;
$('new').onclick = () => {
  $('cwd').value = defaultFolder();
  $('projectRoot').textContent = 'Workspace root · ' + settings.root;
  $('write').checked = false;
  $('profile').replaceChildren(...settings.profiles.map((p) => new Option(profileName(p), p)));
  $('launchError').textContent = '';
  access();
  loadLibrary().then(() => offerSaved('launchWho', null, ''));
  $('launcher').showModal();
};
$('launch').onsubmit = async (e) => {
  e.preventDefault();
  if ($('start').disabled) return;
  $('start').disabled = true;
  $('start').textContent = 'Starting…';
  try {
    const response = await api('action', {
      action: 'start',
      agent: $('agent').value,
      profile: $('profile').value,
      model: $('model').value.trim(),
      cwd: $('cwd').value.trim(),
      write: $('write').checked,
      prompt: launchedAs() ? $('task').value + '\n\nWork like this:\n' + launchedAs().how : $('task').value,
      request: crypto.randomUUID(),
    });
    $('task').value = '';
    $('launcher').close();
    resetFilters();
    document.body.classList.add('detail');
    go('#/sessions');
    await refresh(response.id, true);
  } catch (e) {
    $('launchError').textContent = e.message;
  } finally {
    $('start').disabled = false;
    $('start').textContent = 'Start agent';
  }
};
$('rex').onclick = async () => {
  $('panes').showModal();
  $('focus').hidden = $('screen').hidden = true;
  $('paneRows').replaceChildren();
  $('paneStatus').textContent = 'Looking for agent panes…';
  try {
    const panes = await api('panes');
    $('paneStatus').textContent = panes.length ? '' : 'No recognized agent panes.';
    for (const pane of panes) {
      const button = document.createElement('button');
      button.innerHTML =
        esc([pane.program.app, pane.program.state, pane.label].filter(Boolean).join(' · ')) +
        '<small>' +
        esc(pane.program.cwd) +
        ' · ' +
        esc(pane.block.slice(-8)) +
        '</small>';
      button.onclick = async () => {
        $('focus').hidden = $('screen').hidden = true;
        $('paneStatus').textContent = 'Loading…';
        try {
          const result = await api('preview', pane);
          $('screen').textContent = result.screen;
          $('screen').hidden = false;
          $('screen').scrollTop = $('screen').scrollHeight;
          $('focus').hidden = settings.readOnly;
          $('paneStatus').textContent = pane.block;
          $('focus').onclick = async () => {
            try {
              await api('focus', pane);
              $('panes').close();
            } catch (e) {
              $('paneStatus').textContent = e.message;
            }
          };
        } catch (e) {
          $('paneStatus').textContent = e.message;
        }
      };
      $('paneRows').append(button);
    }
  } catch (e) {
    $('paneStatus').textContent = e.message;
  }
};
refresh(null, true);
setInterval(() => {
  if (mode !== 'sessions' || resting()) return;
  if (!document.hidden && !document.querySelector('dialog[open]') && !frozen) refresh();
  loadOverview();
}, 3500);
document.addEventListener('visibilitychange', () => {
  if (!document.hidden && mode === 'sessions') refresh();
});

function windowTime(reset) {
  if (!reset) return 'Reset unavailable';
  const when = new Date(reset * 1000);
  const absolute = when.toLocaleString(undefined, {
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
    timeZoneName: 'short',
  });
  const minutes = Math.ceil((when - Date.now()) / 60000);
  if (minutes <= 0) return 'Window ended · ' + absolute;
  const parts = [
    Math.floor(minutes / 1440) + 'd',
    Math.floor((minutes % 1440) / 60) + 'h',
    (minutes % 60) + 'm',
  ]
    .filter((x) => !x.startsWith('0'))
    .slice(0, 2);
  return absolute + ' · in ' + parts.join(' ');
}
function quotaWindows(windows, historical) {
  const now = Date.now() / 1000;
  const next = windows
    .map((w) => w.reset)
    .filter((v) => v > now)
    .sort((a, b) => a - b)[0];
  return windows
    .map((w) => {
      const expired = w.reset && w.reset <= now;
      const percent = w.left == null ? '' : Number(w.left.toFixed(1)) + '%';
      const progress =
        w.left == null
          ? ''
          : '<progress value="' +
            Math.max(0, Math.min(w.left, 100)) +
            '" max="100" aria-label="Remaining"></progress>';
      return (
        '<div class="quota ' +
        (expired ? 'expired' : w.left != null && w.left < 15 ? 'low' : '') +
        '"><div class="spread"><strong>' +
        esc(w.name) +
        '</strong><b>' +
        (percent ? percent + (historical || expired ? ' left then' : ' left') : 'Unavailable') +
        '</b></div>' +
        progress +
        '<div class="sub">' +
        (next && next === w.reset ? 'Next reset · ' : '') +
        esc(windowTime(w.reset)) +
        '</div></div>'
      );
    })
    .join('');
}
let detailsRequest = 0;
function closeUsage() {
  if ($('usagePanel').hidden) return;
  const focused = $('usagePanel').contains(document.activeElement);
  detailsRequest++;
  $('usagePanel').hidden = true;
  if (!current) return;
  header();
  if (focused) $('sessionMenu').querySelector('summary').focus();
}
function toggleUsage() {
  if (!$('usagePanel').hidden) return closeUsage();
  $('usagePanel').hidden = false;
  header();
  showDetails(current);
  if (usageSheet.matches) $('closeUsage').focus();
}
$('closeUsage').onclick = closeUsage;
async function showDetails(s, refresh = false) {
  const serial = ++detailsRequest;
  const location = esc([s.agent, shownProfile(s), s.model, s.host].filter(Boolean).join(' · '));
  const intro =
    '<div class="usageIntro"><strong>' +
    esc(s.title) +
    '</strong><div class="sub">' +
    location +
    '</div></div>';
  $('accountBody').innerHTML = intro + '<p class="sub">Checking account and limits…</p>';
  $('checked').textContent = '';
  $('refreshUsage').disabled = true;
  $('refreshUsage').onclick = () => showDetails(s, true);
  try {
    const {
      account: a,
      recorded: r,
      association,
      suffix,
    } = await api('details', { id: s.id, refresh });
    if (serial !== detailsRequest) return;
    const account =
      a.email ||
      { apiKey: 'API key', amazonBedrock: 'Amazon Bedrock', gcp: 'Google Cloud' }[a.provider] ||
      a.provider ||
      'Unavailable';
    const caption = [a.plan, a.workspace, a.email ? a.provider : ''].filter(Boolean).join(' · ');
    const associationText = {
      matched: 'Matches the account recorded for this chat.',
      user: 'Same user. Workspace match could not be confirmed.',
      workspace: 'Same workspace. The original user is unconfirmed.',
      different:
        'This conversation was recorded under a different user or workspace. Current limits do not describe that account.',
      unknown:
        s.host !== 'Local'
          ? 'No verified remote account.'
          : 'The account that created this chat could not be verified.',
    }[association];
    const hasSnapshot = r.windows.length && !a.windows.length;
    const recorded = [
      r.plan,
      r.provider,
      r.tokens != null ? Number(r.tokens).toLocaleString() + ' session tokens' : '',
      suffix ? 'ID ending in ' + suffix : '',
    ].filter(Boolean);
    $('accountBody').innerHTML =
      intro +
      (s.host === 'Local'
        ? '<h2 class="cap">Signed in as</h2><div class="accountId">' +
          esc(account) +
          '</div><div class="sub">' +
          esc(caption) +
          '</div>'
        : '') +
      '<p class="association ' +
      (['matched', 'different'].includes(association) ? association : '') +
      '">' +
      (association === 'matched'
        ? '<svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16"><path d="M3 8.5l3.2 3.2L13 5"/></svg>'
        : '') +
      '<span>' +
      esc(associationText) +
      '</span></p>' +
      (s.host === 'Local' && !hasSnapshot ? '<h2 class="cap">Current limits</h2>' : '') +
      (a.windows.length
        ? quotaWindows(a.windows, false)
        : hasSnapshot
          ? '<p class="sub">Showing the latest limits recorded in this conversation.</p>'
          : '<p class="sub">Remaining usage and next reset unavailable.</p>') +
      (a.notice && !(hasSnapshot && s.agent === 'Claude Code')
        ? '<p class="sub sourceNote">' + esc(a.notice) + '</p>'
        : '') +
      (r.windows.length || recorded.length
        ? '<details class="recorded" ' +
          (!a.windows.length || association === 'different' ? 'open' : '') +
          '><summary class="cap">Recorded for this chat</summary><div><p class="sub">' +
          esc(recorded.join(' · ')) +
          '</p>' +
          (r.at ? '<p class="sub">Snapshot · ' + esc(fullDate(r.at)) + '</p>' : '') +
          quotaWindows(r.windows, true) +
          '</div></details>'
        : '') +
      '<dl class="facts"><dt>Folder</dt><dd class="session-path">' +
      esc(s.cwd || 'Unknown') +
      '</dd><dt>Session</dt><dd class="threadId">' +
      esc(s.native) +
      '</dd><dt>Length</dt><dd>' +
      esc(s.count + ' messages' + (s.tools ? ' · ' + s.tools + ' tool calls' : '')) +
      '</dd></dl>';
    $('checked').textContent = a.checked
      ? 'Checked ' + fullDate(a.checked * 1000)
      : 'Saved history only';
  } catch (e) {
    if (serial !== detailsRequest) return;
    $('accountBody').innerHTML = intro + '<p class="error">' + esc(e.message) + '</p>';
  } finally {
    if (serial === detailsRequest) $('refreshUsage').disabled = false;
  }
}
