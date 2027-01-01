'use strict';
/* What others see of the goals that were shared with them. It only reads. */
const $ = (id) => document.getElementById(id);
const esc = (s) =>
  String(s ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
const plural = (n, one) => n + ' ' + one + (n === 1 ? '' : 's');
const pill = ([tone, text]) => '<span class="pill ' + tone + '">' + text + '</span>';
function ago(t) {
  const m = Math.floor((Date.now() - t) / 60000);
  if (m < 1) return 'just now';
  if (m < 60) return m + 'm ago';
  if (m < 1440) return Math.floor(m / 60) + 'h ago';
  if (m < 7 * 1440) return Math.floor(m / 1440) + 'd ago';
  return new Date(t).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
}
/** Text of an agent, with the little formatting that it uses. */
const rich = (text) =>
  text
    .split('```')
    .map((part, i) =>
      i % 2
        ? '<pre>' + esc(part.replace(/^[\w+.-]*\n/, '').trimEnd()) + '</pre>'
        : esc(part)
            .replace(/^#{1,4} (.+)$/gm, '<strong class="heading">$1</strong>')
            .replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>')
            .replace(/`([^`\n]+)`/g, '<code>$1</code>'),
    )
    .join('');
// The address says which goal this is. Without one it is the list.
const goalId = /^\/g\/([^/]+)$/.exec(location.pathname)?.[1];
let view = null,
  openTask = 0,
  full = null,
  shown = '';

async function read(path) {
  const r = await fetch('/api/' + path);
  if (!r.ok) throw Object.assign(Error('Request failed'), { status: r.status });
  return r.json();
}
/** Whether the connection works, and why not. */
function connected(text = '') {
  $('connection').textContent = text || 'Connected';
  $('connection').className = text ? 'fail' : 'ok';
}
/** Replace the page only when it changed, and keep the keyboard focus. */
function paint(html) {
  if (html === shown) return;
  shown = html;
  const key = document.activeElement?.dataset.key;
  $('goalBody').innerHTML = html;
  // The page allows no inline styles, so widths are set from here.
  for (const el of $('goalBody').querySelectorAll('[data-width]')) el.style.width = el.dataset.width + '%';
  if (key) $('goalBody').querySelector('[data-key="' + CSS.escape(key) + '"]')?.focus({ preventScroll: true });
}
const live = (g) => Object.values(g.counts).reduce((n, c) => n + c, 0) - g.counts.cancelled;
function bar(g) {
  const c = g.counts;
  const parts = { done: c.done, busy: c.running + c.checking, wait: c.asking + c.proposed, bad: c.failed };
  return (
    '<span class="bar" aria-hidden="true">' +
    Object.entries(parts)
      .filter(([, n]) => n)
      .map(([k, n]) => '<span class="' + k + '" data-width="' + (100 * n) / live(g) + '"></span>')
      .join('') +
    '</span>'
  );
}
const stateOf = (g) =>
  g.state === 'done'
    ? ['s3', 'Closed']
    : g.counts.done && g.counts.done === live(g)
      ? ['s2', 'Finished']
      : g.state === 'paused'
        ? ['s3', 'Paused']
        : ['s1', 'Active'];
const progress = (g) =>
  '<b>' +
  g.counts.done +
  ' of ' +
  live(g) +
  ' done' +
  (g.counts.running ? ' · ' + g.counts.running + ' running' : '') +
  '</b><span>Started ' +
  ago(g.created) +
  '</span><span>Updated ' +
  ago(g.updated) +
  '</span>';
const listMarkup = ({ goals }) =>
  '<div class="columnHead"><h1>Goals shared with you</h1><span>' +
  goals.length +
  '</span></div>' +
  (goals.length
    ? '<div id="goalRows">' +
      goals
        .map(
          (g) =>
            '<a class="goalRow" data-key="' +
            esc(g.id) +
            '" href="/g/' +
            esc(g.id) +
            '"><strong>' +
            esc(g.title) +
            '</strong>' +
            bar(g) +
            '<span class="count">' +
            g.counts.done +
            ' of ' +
            live(g) +
            ' done' +
            (g.counts.running ? ' · ' + g.counts.running + ' running' : '') +
            '</span>' +
            pill(stateOf(g)) +
            '</a>',
        )
        .join('') +
      '</div>'
    : '<p class="nothing">Nothing is shared with you right now.</p>');

const groups = [
  ['Running', ['running', 'checking']],
  ['Waiting for the owner', ['asking', 'failed']],
  ['Up next', ['todo']],
  ['Proposed', ['proposed']],
  ['Done', ['done']],
  ['Cancelled', ['cancelled']],
];
const states = {
  asking: ['s0', 'Question'],
  failed: ['s4', 'Failed'],
  proposed: ['s1', 'Proposed'],
  running: ['s1', 'Running'],
  checking: ['s1', 'In review'],
  todo: ['s3', 'Up next'],
  done: ['s2', 'Done'],
  cancelled: ['s3', 'Cancelled'],
};
const field = (name, text) =>
  text ? '<div><h4 class="cap">' + name + '</h4><div class="text">' + rich(text) + '</div></div>' : '';
function taskMarkup(t) {
  const open = t.n === openTask,
    known = full?.n === t.n;
  return (
    '<li class="task"><button class="taskHead" data-key="' +
    t.n +
    '" data-open="' +
    t.n +
    '" aria-expanded="' +
    open +
    '"><span class="dot ' +
    states[t.state][0] +
    '" role="img" aria-label="' +
    states[t.state][1] +
    '"></span><span class="taskText"><strong>' +
    esc(t.title) +
    '</strong></span><span class="taskMeta">' +
    (t.finished ? '<span>' + ago(t.finished) + '</span>' : '') +
    '<span class="num">#' +
    t.n +
    '</span></span></button>' +
    (open
      ? '<div class="taskBody">' +
        (known
          ? field('Brief', full.brief) + field('Result', full.result) ||
            '<p class="soft">There is no more to read about this task.</p>'
          : '<p class="soft">Loading…</p>') +
        '</div>'
      : '') +
    '</li>'
  );
}
function goalMarkup({ goal: g, tasks, notes, changes }) {
  const count = (of) => of.reduce((n, s) => n + g.counts[s], 0),
    total = live(g) + g.counts.cancelled;
  return (
    '<div id="goalHead"><div class="goalTop"><nav class="crumb" aria-label="Breadcrumb"><a href="/" data-key="crumb">Goals</a></nav><div class="goalTitle"><h1>' +
    esc(g.title) +
    '</h1><div class="goalActs">' +
    (changes ? '<button id="showDiff" data-key="diff">Show code changes</button>' : '') +
    '</div></div>' +
    bar(g) +
    '<div class="stats">' +
    progress(g) +
    pill(stateOf(g)) +
    '</div></div>' +
    (g.brief ? '<div class="text">' + rich(g.brief) + '</div>' : '') +
    '</div><div id="tasks"><div id="taskGroups">' +
    groups
      .map(([name, of]) => [name, of, tasks.filter((t) => of.includes(t.state))])
      .filter(([, , own]) => own.length)
      .map(
        ([name, of, own]) =>
          '<section class="taskGroup"><div class="groupHead"><h2>' +
          name +
          '</h2><span>' +
          count(of) +
          '</span></div><ul>' +
          own.map(taskMarkup).join('') +
          '</ul></section>',
      )
      .join('') +
    (tasks.length ? '' : '<p class="nothing">There are no tasks yet.</p>') +
    '</div>' +
    (tasks.length < total
      ? '<small>Showing ' + tasks.length + ' of ' + plural(total, 'task') + '.</small>'
      : '') +
    '</div>' +
    (notes
      ? '<aside id="goalSide" aria-labelledby="notesTitle"><h2 id="notesTitle">Shared notes</h2><ul id="sideList">' +
        notes
          .map(
            (n) =>
              '<li><span class="entryText">' +
              (n.task ? '<strong>#' + n.task + '</strong> ' : '') +
              rich(n.text) +
              '</span><small>' +
              ago(n.at) +
              '</small></li>',
          )
          .join('') +
        '</ul>' +
        (notes.length ? '' : '<small>Nothing yet.</small>') +
        '</aside>'
      : '')
  );
}
function render() {
  $('you').textContent = 'You are ' + view.you + '.';
  document.title = (view.goal ? view.goal.title + ' · ' : '') + 'Tyrant';
  paint(goalId ? goalMarkup(view) : listMarkup(view));
}
const stamp = (t) => t && [t.n, t.state, t.finished].join(':');
/** The open task, again only when it changed. */
async function readTask() {
  const n = openTask,
    row = view.tasks.find((t) => t.n === n);
  if (!row || (full && stamp(full) === stamp(row))) return;
  const { task } = await read('goal/' + goalId + '/task/' + n);
  if (n !== openTask) return;
  full = task;
  render();
}
function lost(e) {
  if (e.status !== 404 && e.status !== 403) return connected('Connection lost');
  view = null;
  document.title = 'Tyrant';
  $('diffDialog').close();
  connected();
  paint(
    '<div class="nothing"><p>' +
      (e.status === 404
        ? 'This goal is no longer shared with you.</p><p><a href="/">All goals shared with you</a>'
        : 'Open this through your Tailscale network. Tyrant could not see who you are.') +
      '</p></div>',
  );
}
let asked = 0,
  latest = 0;
async function load() {
  const serial = ++asked;
  try {
    const v = await read(goalId ? 'goal/' + goalId : 'goals');
    // An answer that took long may be older than what is shown.
    if (serial < latest) return;
    latest = serial;
    view = v;
    connected();
    render();
    if (goalId) await readTask();
  } catch (e) {
    if (serial >= latest) lost(e);
  }
}

/* What changed */

const LONG = 2000;
let files = [];
/** The files of a unified diff: {name, lines}. */
const parse = (text) =>
  text
    .split(/^(?=diff --git )/m)
    .filter((part) => part.startsWith('diff --git '))
    .map((part) => {
      const at = part.search(/^@@/m),
        head = at < 0 ? part : part.slice(0, at),
        names = head.split('\n', 1)[0].slice(11);
      // Both names are the same unless a later line says otherwise.
      const name =
        /^\+\+\+ "?b\/(.*?)"?\t?$/m.exec(head)?.[1] ||
        /^rename to "?(.*?)"?$/m.exec(head)?.[1] ||
        names.slice(2, (names.length - 1) / 2);
      return { name, lines: at < 0 ? [] : part.slice(at).replace(/\n$/, '').split('\n') };
    });
const tones = { '+': 'plus', '-': 'minus', '@': 'hunk' };
const count = (f, sign) => f.lines.filter((l) => l[0] === sign).length;
/** Fill a file that is open. All of a long change at once would take too long. */
function fillFile(el) {
  const box = el.querySelector('.code');
  if (!el.open || box.firstChild) return;
  const { lines } = files[el.dataset.file];
  box.innerHTML = lines.length
    ? '<pre>' +
      lines.map((l) => '<span class="' + (tones[l[0]] || '') + '">' + esc(l) + '\n</span>').join('') +
      '</pre>'
    : '<p class="soft">No text to show.</p>';
}
async function openDiff() {
  $('diffText').replaceChildren();
  $('diffStat').textContent = 'Loading…';
  $('diffDialog').showModal();
  let v;
  try {
    v = await read('goal/' + goalId + '/diff');
  } catch (e) {
    $('diffStat').textContent = e.status === 404 ? 'The changes are not shared with you.' : 'Connection lost. Try again.';
    return;
  }
  files = parse(v.diff);
  const long = files.reduce((n, f) => n + f.lines.length, 0) > LONG;
  $('diffStat').textContent = v.clipped
    ? 'This change is too long to show in full. These are its first ' + plural(files.length, 'file') + '.'
    : files.length
      ? plural(files.length, 'file') + ' changed'
      : 'There are no changes to show.';
  $('diffText').innerHTML = files
    .map(
      (f, i) =>
        '<details class="file" data-file="' +
        i +
        '"' +
        (long ? '' : ' open') +
        '><summary><span class="path">' +
        esc(f.name) +
        '</span><span class="counts"><span class="plus">+' +
        count(f, '+') +
        '</span> <span class="minus">−' +
        count(f, '-') +
        '</span></span></summary><div class="code" tabindex="0" role="region" aria-label="Changes in ' +
        esc(f.name) +
        '"></div></details>',
    )
    .join('');
  for (const el of $('diffText').children) {
    fillFile(el);
    el.ontoggle = () => fillFile(el);
  }
}
$('closeDiff').onclick = () => $('diffDialog').close();
$('goalBody').onclick = (e) => {
  if (e.target.closest('#showDiff')) return openDiff();
  const b = e.target.closest('[data-open]');
  if (!b) return;
  const n = Number(b.dataset.open);
  openTask = openTask === n ? 0 : n;
  full = null;
  render();
  readTask().catch(lost);
};
document.addEventListener('visibilitychange', () => document.hidden || load());
load();
setInterval(() => document.hidden || load(), 5000);
