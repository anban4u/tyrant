'use strict';
/* Goals: the Command view, one goal, and their dialogs. Helpers and shared state are in app.js. */
const plural = (n, one, many = one + 's') => n + ' ' + (n === 1 ? one : many);
const pill = (tone, text) => '<span class="pill ' + tone + '">' + esc(text) + '</span>';
const actButton = (verb, label, look = '', data = '') =>
  '<button data-do="' +
  verb +
  '" data-key="' +
  verb +
  '" class="' +
  look +
  '"' +
  data +
  '>' +
  label +
  '</button>';
/** What a goal changed: "3 files changed · +20 −4". */
const changeText = (c) => plural(c.files, 'file') + ' changed · +' + c.added + ' −' + c.removed;
const joined = (names) =>
  names.length > 1 ? names.slice(0, -1).join(', ') + ' and ' + names.at(-1) : names.join('');
// Read-only until the server has said otherwise.
const canChange = () => settings.readOnly === false;
function ago(t, long = false) {
  const text = age(t);
  if (text === 'now') return 'just now';
  const unit = /^(\d+)([mhd])$/.exec(text);
  if (!unit) return text;
  return (
    (long ? plural(Number(unit[1]), { m: 'minute', h: 'hour', d: 'day' }[unit[2]]) : text) + ' ago'
  );
}
/** How long until `t`: "3h". */
function ahead(t) {
  const m = Math.max(1, Math.ceil((t - Date.now()) / 60000));
  if (m < 60) return m + 'm';
  return m < 1440 ? Math.round(m / 60) + 'h' : Math.round(m / 1440) + 'd';
}
/** When the contact to the machine of a running task was lost, or 0. */
const lostAt = (t) => (t.state === 'running' && t.runner.machine && machineOf(t.runner.machine)?.lost) || 0;
const machineOf = (name) => overview?.machines.find((m) => m.name === name);
/** An agent, with its profile where there are several. */
function agentName(r) {
  const profiles = (r.machine ? machineOf(r.machine)?.profiles : settings.profiles) || [];
  return r.agent + (r.agent === 'Claude Code' && profiles.length > 1 ? ' · ' + profileName(r.profile) : '');
}
const runnerName = (r) => agentName(r) + (r.machine ? ' on ' + r.machine : '');

/* Lists that update in place */

// A press that has not become a click yet. Replacing its target now would lose the click.
let pressed = 0;
document.addEventListener('pointerdown', () => (pressed = Date.now()), true);
for (const end of ['pointerup', 'pointercancel'])
  document.addEventListener(end, () => (pressed = 0), true);
const pressing = () => Date.now() - pressed < 2000;
// Being typed in, or waiting for the server.
const held = (el) =>
  !!el.dataset.busy ||
  [...el.querySelectorAll('input')].some((i) => i.value || i === document.activeElement);
// The page allows no inline styles, so widths are set from here.
function fill(box) {
  for (const el of box.querySelectorAll('[data-width]')) el.style.width = el.dataset.width + '%';
}
const mold = document.createElement('template');
/** Show `items` ([key, markup]) in `box`. Only elements whose markup changed are replaced. */
function sync(box, items) {
  const old = new Map([...box.children].map((el) => [el.dataset.key, el]));
  const next = items.map(([key, html]) => {
    const el = old.get(key);
    if (el && (el._html === html || held(el))) return el;
    mold.innerHTML = html;
    const made = mold.content.firstElementChild;
    made.dataset.key = key;
    made._html = html;
    fill(made);
    if (el) {
      const active = document.activeElement;
      const twin =
        el === active
          ? made
          : el.contains(active) &&
            [...made.querySelectorAll('a, button')].find((b) => b.textContent === active.textContent);
      el.replaceWith(made);
      if (twin) twin.focus({ preventScroll: true });
    }
    return made;
  });
  const kept = new Set(next);
  for (const el of [...box.children]) if (!kept.has(el)) el.remove();
  next.forEach((el, i) => {
    if (box.children[i] !== el) box.insertBefore(el, box.children[i] || null);
  });
}

/* Where we are: #/command, #/goal/ID or #/sessions. An empty hash is the default place. */

let goalId = '';
function place() {
  const [, name, id = ''] = /^#\/(command|sessions|goal(?=\/))(?:\/([\w-]+))?$/.exec(location.hash) || [];
  if (name) return [name, name === 'goal' ? id : ''];
  if (!overview) return null;
  return [overview.goals.length || overview.inbox.length ? 'command' : 'sessions', ''];
}
function route() {
  const next = place();
  if (!next || (next[0] === mode && next[1] === goalId)) return;
  const left = document.activeElement;
  [mode, goalId] = next;
  $('library').hidden = $('search').hidden = mode !== 'sessions';
  $('command').hidden = mode !== 'command';
  $('goalView').hidden = mode !== 'goal';
  for (const a of $('modes').children) {
    const active = (a.hash === '#/sessions') === (mode === 'sessions');
    if (active) a.setAttribute('aria-current', 'page');
    else a.removeAttribute('aria-current');
  }
  $('new').classList.toggle('primary', mode === 'sessions');
  $('newGoal').classList.toggle('primary', mode !== 'sessions');
  if (mode === 'sessions') {
    refresh();
    loadOverview();
    return;
  }
  // The page itself does not scroll, so the keyboard needs a starting point inside the view.
  if (left === document.body || !left.offsetParent)
    $(mode === 'goal' ? 'goalView' : 'command').focus({ preventScroll: true });
  if (mode === 'goal') {
    showGoal();
    loadGoal();
  } else renderCommand();
  loadOverview();
}
function go(hash) {
  if (location.hash !== hash) location.hash = hash;
  route();
}
window.addEventListener('hashchange', route);
function openGoal(id, n = 0) {
  go('#/goal/' + id);
  if (!n) return;
  openTask = reveal = n;
  renderGoal();
}
async function openSession(id, view) {
  if (!byId.has(id)) await refresh();
  if (!byId.has(id)) return toast('The transcript is not indexed yet.');
  resetFilters();
  filters.view = view;
  document.body.classList.add('detail');
  go('#/sessions');
  await refresh(id, true);
  document.querySelector('#list .selected')?.scrollIntoView({ block: 'nearest' });
}

/* The overview */

let asked = 0,
  shown = 0;
async function loadOverview() {
  const serial = ++asked;
  try {
    const v = await api('overview', since ? { since } : {});
    if (serial < shown) return;
    shown = serial;
    overview = v;
  } catch {
    if (serial > shown) disconnected();
    return;
  }
  connected();
  document.title = (overview.inboxTotal ? '(' + overview.inboxTotal + ') ' : '') + 'Tyrant';
  noteVisit(overview.digest);
  if (!mode) route();
  else if (mode === 'command') renderCommand();
}
const reload = () => Promise.all([loadOverview(), mode === 'goal' && loadGoal()]);

/* Since you were last here */

const AWAY = 30 * 60000;
let since = 0;
function checkAway() {
  const seen = Number(localStorage.tyrantSeen);
  if (!since && seen && Date.now() - seen > AWAY) since = seen;
}
const news = (d) =>
  [
    d.done && plural(d.done, 'task') + ' finished',
    d.finished && plural(d.finished, 'goal') + ' completed',
    d.asked && plural(d.asked, 'question') + ' asked',
    d.failed && plural(d.failed, 'task') + ' failed',
  ].filter(Boolean);
function noteVisit(digest) {
  if (since && digest) {
    const items = news(digest);
    if (items.length) {
      paint(
        $('digest'),
        '<strong>Since you were last here, ' +
          esc(ago(since, true)) +
          '</strong>' +
          items.map((t) => '<span>' + t + '</span>').join('') +
          '<button id="dismiss" data-key="dismiss">Dismiss</button>',
      );
      $('digest').hidden = false;
      return;
    }
    since = 0;
  }
  if (!since && !document.hidden && document.hasFocus()) localStorage.tyrantSeen = Date.now();
}
$('digest').onclick = (e) => {
  if (e.target.id !== 'dismiss') return;
  since = 0;
  localStorage.tyrantSeen = Date.now();
  $('digest').hidden = true;
};

/* Actions. `t` says what is acted on: {goal, goalTitle, n, title} or an approval. */

const goalAction = (action, data) =>
  api('goal-action', { action, request: crypto.randomUUID(), ...data });
const about = (action) => (t) => goalAction(action, { id: t.goal, n: t.n });
const setState = (state) => (t) => goalAction('state', { id: t.goal, state });
const decideApproval = (action) => (t) =>
  api('action', { action, id: t.session, version: t.version, request: crypto.randomUUID() });
const changes = {
  answer: (t, answer) => goalAction('answer', { id: t.goal, n: t.n, answer }),
  retry: about('retry'),
  accept: about('accept'),
  cancel: about('cancel'),
  approve: (t) => goalAction('approve-plan', { id: t.goal, ns: [t.n] }),
  'approve-plan': (t) => goalAction('approve-plan', { id: t.goal }),
  'reject-plan': (t) => goalAction('reject-plan', { id: t.goal }),
  active: setState('active'),
  paused: setState('paused'),
  done: setState('done'),
  merge: (t) => goalAction('merge', { id: t.goal }),
  allow: decideApproval('accept'),
  decline: decideApproval('decline'),
  'resume-account': ({ machine, agent, profile }) =>
    goalAction('resume-account', { machine, agent, profile }),
  'pause-machine': ({ name }) => goalAction('update-machine', { name, enabled: false }),
  'resume-machine': ({ name }) => goalAction('update-machine', { name, enabled: true }),
  'remove-machine': ({ name }) => goalAction('remove-machine', { name }),
};
const questions = {
  cancel: (t) => 'Cancel the task “' + t.title + '”?',
  'reject-plan': (t) => 'Reject all proposed tasks of “' + t.goalTitle + '”?',
  'remove-machine': (t) => 'Remove “' + t.name + '”? Goals that use only this machine will wait.' +
    // Running tasks prevent this, so what is left was cancelled.
    (t.running ? ' A cancelled agent may still be working there, and will not be stopped.' : ''),
  merge: (t) => 'Merge “' + t.goalTitle + '” into the branch ' + t.base + ' in ' + t.cwd + '?',
};
const visits = {
  open: (t) => openGoal(t.goal),
  'open-task': (t) => openGoal(t.goal, t.n),
  'add-task': (t) => {
    openGoal(t.goal);
    openTaskDialog(t.goal);
  },
  settings: () => openGoalDialog(board.goal),
  diff: (t) => openDiff(t.goal, t.n, t.n ? '#' + t.n + ' ' + t.title : t.goalTitle),
  session: (t) => openSession(t.session, 'all'),
  slots: (t) => openMachineDialog(t),
  transcript: (t) => openSession(t.session, 'workers'),
};
/** Run one action for the card, row or header `el`, which stays inactive until it is over. */
async function perform(el, t, verb, answer) {
  if (visits[verb]) return visits[verb](t);
  if (el.dataset.busy || (questions[verb] && !confirm(questions[verb](t)))) return;
  el.dataset.busy = 1;
  const active = document.activeElement,
    key = el.contains(active) ? active.dataset.key : '';
  if (el.contains(active) && el.tabIndex === -1 && el.hasAttribute('tabindex'))
    el.focus({ preventScroll: true });
  const parts = [...el.querySelectorAll('button, input')].filter((b) => !b.disabled);
  for (const b of parts) b.disabled = true;
  try {
    await changes[verb](t, answer);
    for (const i of el.querySelectorAll('input')) i.value = '';
  } catch (e) {
    toast(e.message);
  }
  delete el.dataset.busy;
  await reload();
  for (const b of parts) b.disabled = false;
  if (document.activeElement !== document.body || mode !== 'goal') return;
  const again =
    (t.n && $('taskGroups').querySelector('[data-open="' + t.n + '"]')) ||
    (key && (el.querySelector('[data-key="' + key + '"]') || el.querySelector('button')));
  again?.focus({ preventScroll: true });
}
// Answer forms and [data-do] buttons work the same in the inbox and in a goal.
function listen(box, find) {
  box.addEventListener('click', (e) => {
    const b = e.target.closest('[data-do]');
    if (b) perform(...find(b), b.dataset.do, b.dataset.answer);
  });
  box.addEventListener('submit', (e) => {
    e.preventDefault();
    const answer = e.target.querySelector('input').value.trim();
    if (answer) perform(...find(e.target), 'answer', answer);
  });
}
const optionButtons = (options) =>
  options
    .map((o, i) =>
      actButton('answer', '<b>' + (i + 1) + '</b>' + esc(o), 'option', ' data-answer="' + esc(o) + '"'),
    )
    .join('');
const answerForm = (title) =>
  '<form class="answer"><input aria-label="Answer for ' +
  esc(title) +
  '" placeholder="Or type an answer…" maxlength="8000" autocomplete="off" /><button>Send</button></form>';

/* Command: the inbox */

let inbox = new Map();
const cardKey = (i) =>
  i.kind === 'approval'
    ? ['approval', i.session, i.version].join(':')
    : // A question asked again is a new card, so a half-typed answer cannot reach the wrong one.
      [i.kind, i.goal, i.task, i.kind === 'ask' ? i.at : ''].join(':');
const cards = {
  ask: (i) => ({
    pill: pill('s0', 'Question'),
    main: i.text,
    more: i.waiting ? plural(i.waiting, 'task waits', 'tasks wait') + ' on this one' : '',
    change: optionButtons(i.options) + answerForm(i.title),
  }),
  plan: (i) => {
    const titles = i.text.split('; ');
    return {
      pill: pill('s1', 'Plan ready'),
      main: plural(i.count, 'task') + ' proposed',
      list: '<ol>' + titles.map((t) => '<li>' + esc(t) + '</li>').join('') + '</ol>',
      more: i.count > titles.length ? 'and ' + (i.count - titles.length) + ' more' : '',
      change: actButton('approve-plan', 'Approve all', 'primary'),
      visit: actButton('open', 'Review tasks'),
      last: actButton('reject-plan', 'Reject'),
    };
  },
  failed: (i) => ({
    pill: pill('s4', 'Failed'),
    main: i.count < 3 ? 'The work could not be landed' : 'Gave up after 3 attempts',
    more: i.text,
    change: actButton('retry', 'Retry'),
    visit: actButton('open-task', 'Open task'),
    last: actButton('cancel', 'Cancel task'),
  }),
  finished: (i) =>
    i.changes
      ? {
          pill: pill('s2', 'Goal finished'),
          main: changeText(i.changes),
          more: i.text,
          change: i.base ? actButton('merge', 'Merge into ' + esc(i.base), 'primary') : '',
          visit: actButton('diff', 'Show changes'),
          last: actButton('done', 'Mark goal done') + actButton('open', 'Open'),
        }
      : {
          pill: pill('s2', 'Goal finished'),
          main: i.text,
          change: actButton('done', 'Mark goal done', 'primary'),
          visit: actButton('open', 'Open'),
          last: actButton('add-task', 'Add a task'),
        },
  approval: (i) => ({
    pill: pill('s0', 'Approval'),
    code: i.text,
    more: i.cwd,
    change: actButton('allow', 'Allow once', 'primary') + actButton('decline', 'Decline'),
    visit: actButton('session', 'Open session'),
  }),
};
function cardMarkup(i) {
  const c = cards[i.kind](i);
  const actions = canChange() ? c.change + (c.visit || '') + (c.last || '') : c.visit || '';
  return (
    '<article class="card panel" tabindex="-1"><div class="cardHead">' +
    c.pill +
    '<span class="where">' +
    (i.goal
      ? '<a href="#/goal/' + esc(i.goal) + '">' + esc(i.goalTitle) + '</a>'
      : '<span>' + esc(i.title) + '</span>') +
    (i.task ? '<i aria-hidden="true">›</i><span>#' + i.task + ' ' + esc(i.title) + '</span>' : '') +
    '</span></div>' +
    (c.main ? '<p class="main">' + esc(c.main) + '</p>' : '') +
    (c.code ? '<code>' + esc(c.code) + '</code>' : '') +
    (c.list || '') +
    (c.more ? '<p class="soft">' + esc(c.more) + '</p>' : '') +
    (actions ? '<div class="acts">' + actions + '</div>' : '') +
    '</article>'
  );
}
function renderInbox() {
  const box = $('inbox'),
    at = [...box.children].findIndex((el) => el.contains(document.activeElement));
  inbox = new Map(overview.inbox.map((i) => [cardKey(i), i]));
  sync(
    box,
    [...inbox].map(([key, i]) => [key, cardMarkup(i)]),
  );
  // The focused card is gone. Continue with the one that took its place.
  if (at >= 0 && !box.contains(document.activeElement))
    (box.children[Math.min(at, box.children.length - 1)] || $('command')).focus({
      preventScroll: true,
    });
  const total = overview.inboxTotal,
    busy = overview.goals.filter((g) => g.counts.running).length;
  $('needsCount').textContent = total ? plural(total, 'decision') : '';
  $('keys').hidden = !total || !canChange();
  paint(
    $('inboxNote'),
    total > inbox.size
      ? '<p class="soft">Showing the first ' + inbox.size + ' of ' + total + ' decisions.</p>'
      : total
        ? ''
        : '<div class="calm"><strong>Nothing needs you.</strong><p>' +
          (overview.running
            ? plural(overview.running, 'agent is', 'agents are') +
              ' working on ' +
              plural(busy, 'goal') +
              '.'
            : 'No agents are running.') +
          '</p></div>',
  );
}
listen($('inbox'), (b) => {
  const el = b.closest('.card'),
    i = inbox.get(el.dataset.key);
  return [el, { ...i, n: i.task, cwd: i.cwd || overview.goals.find((g) => g.id === i.goal)?.cwd }];
});

/* Command: the machines and accounts */

const machineStates = {
  connected: ['s2', 'Connected'],
  connecting: ['s3', 'Connecting'],
  offline: ['s4', 'Offline'],
  error: ['s4', 'Problem'],
  off: ['s3', 'Paused'],
};
function machineMarkup(m) {
  const [tone, label] = machineStates[m.state];
  // What the label does not say already.
  const more = m.text.replace('…', '') === label ? '' : m.text;
  return (
    '<div class="machine" tabindex="-1"><strong class="name">' +
    esc(m.name) +
    '</strong>' +
    pill(tone, label) +
    '<span class="working">' +
    m.running +
    ' of ' +
    m.slots +
    ' slots</span>' +
    (canChange()
      ? '<span class="machineActs">' +
        (m.enabled ? actButton('pause-machine', 'Pause', 'quiet') : actButton('resume-machine', 'Resume', 'quiet')) +
        actButton('slots', 'Slots', 'quiet') +
        actButton('remove-machine', 'Remove', 'quiet') +
        '</span>'
      : '') +
    (more
      ? '<p class="soft">' + esc(more) + (m.lost && m.agents.length ? ' · ' + esc(ago(m.lost)) : '') + '</p>'
      : '') +
    '</div>'
  );
}
const accountKey = (a) => [a.machine, a.agent, a.profile].join(':');
function accountMarkup(a) {
  const reserve = overview.reserve,
    // A window that ended is full again.
    windows = a.windows.map((w) => (w.reset * 1000 > Date.now() ? w : { ...w, left: 100, reset: 0 })),
    spent = windows.filter((w) => w.reset && w.left != null && w.left <= reserve),
    left = (w) => (w.left == null ? 'Unknown' : Math.round(w.left) + '% left');
  const back = Math.max(a.hold, ...spent.map((w) => w.reset * 1000));
  const out = a.hold || spent.some((w) => w.left < 1);
  const least = windows.filter((w) => w.left != null).sort((x, y) => x.left - y.left)[0];
  const state = out
    ? '<span class="pill s4" title="' +
      esc(a.reason) +
      '"><span class="wide">Limit reached ·&nbsp;</span>back in ' +
      ahead(back) +
      '</span>'
    : a.usable
      ? ''
      : pill('s0', 'Saving the last ' + reserve + '% for you');
  return (
    '<article class="account panel' +
    (state ? ' stuck' : '') +
    '" tabindex="-1"><div class="accountHead"><strong class="name">' +
    esc(agentName(a)) +
    '</strong><span class="working">' +
    a.running +
    ' running</span>' +
    (state ? '' : '<span class="least">' + (least ? left(least) : 'Limits not known yet') + '</span>') +
    '</div>' +
    (state
      ? '<div class="accountState">' +
        state +
        (out && canChange() ? actButton('resume-account', 'Try now') : '') +
        '</div>'
      : '') +
    '<div class="windows">' +
    (windows.length
      ? windows
          .map(
            (w) =>
              '<div><div class="spread"><span>' +
              esc(w.name) +
              ' <small>' +
              (w.reset ? 'resets in ' + ahead(w.reset * 1000) : 'has reset') +
              '</small></span><b>' +
              left(w) +
              '</b></div><span class="bar" aria-hidden="true">' +
              (w.left
                ? '<span class="' +
                  (w.left <= reserve ? 'wait' : 'busy') +
                  '" data-width="' +
                  Math.min(100, w.left) +
                  '"></span>'
                : '') +
              '</span></div>',
          )
          .join('')
      : '<small>Limits not known yet</small>') +
    '</div></article>'
  );
}
function renderAccounts() {
  const { machines, accounts } = overview;
  $('addMachine').hidden = !canChange();
  $('accounts').hidden = !accounts.length && !machines.length && !canChange();
  const of = (name) =>
    accounts.filter((a) => a.machine === name).map((a) => [accountKey(a), accountMarkup(a)]);
  const here = accounts.reduce((n, a) => n + (a.machine ? 0 : a.running), 0);
  sync($('accountRows'), [
    ...(machines.length
      ? [
          [
            'machine:',
            '<div class="machine"><strong class="name">This computer</strong><span class="working">' +
              here +
              ' running</span></div>',
          ],
        ]
      : []),
    ...of(''),
    ...machines.flatMap((m) => [['machine:' + m.name, machineMarkup(m)], ...of(m.name)]),
  ]);
}
listen($('accountRows'), (b) => {
  const el = b.closest('.account, .machine'),
    { key } = el.dataset;
  return [
    el,
    el.matches('.machine')
      ? machineOf(key.replace('machine:', ''))
      : overview.accounts.find((a) => accountKey(a) === key),
  ];
});

/* Command: the goals */

const waitPill = (g) =>
  g.waitingUntil
    ? pill('s3', 'Waiting for limits · ' + ahead(g.waitingUntil))
    : g.waitingFor
      ? pill('s3', 'Waiting for ' + g.waitingFor)
      : '';
const live = (g) => g.total - g.counts.cancelled;
function bar(g) {
  const c = g.counts,
    all = live(g);
  const parts = {
    done: c.done,
    busy: c.running + c.checking,
    wait: c.asking + c.proposed,
    bad: c.failed,
  };
  return (
    '<span class="bar" aria-hidden="true">' +
    Object.entries(parts)
      .filter(([, n]) => n)
      .map(([k, n]) => '<span class="' + k + '" data-width="' + (100 * n) / all + '"></span>')
      .join('') +
    '</span>'
  );
}
function goalPill(g) {
  const c = g.counts;
  if (g.state === 'paused') return pill('s3', 'Paused');
  if (g.state === 'done') return pill('s3', 'Done');
  if (c.asking) return pill('s0', plural(c.asking, 'question'));
  if (c.proposed) return pill('s0', 'Plan ready');
  if (c.failed) return pill('s0', c.failed + ' failed');
  if (g.merged) return g.finished ? pill('s2', 'Merged') : '';
  return g.finished ? pill('s0', 'Finished') : '';
}
function goalMarkup(g) {
  const busy = g.counts.running + g.counts.checking;
  return (
    '<a class="goalRow panel" href="#/goal/' +
    esc(g.id) +
    '"><span class="goalTop"><strong>' +
    esc(g.title) +
    '</strong>' +
    goalPill(g) +
    waitPill(g) +
    '</span>' +
    bar(g) +
    '<span class="stats"><b>' +
    g.counts.done +
    ' of ' +
    live(g) +
    ' done' +
    (busy ? ' · ' + busy + ' running' : '') +
    '</b>' +
    (g.last
      ? '<span class="last"><span class="name">' +
        esc(g.last) +
        '</span><span>&nbsp;· ' +
        esc(ago(g.lastAt)) +
        '</span></span>'
      : '') +
    '</span></a>'
  );
}
function renderGoals() {
  const open = overview.goals.filter((g) => g.state !== 'done'),
    done = overview.goals.filter((g) => g.state === 'done'),
    paused = open.filter((g) => g.state === 'paused').length,
    active = open.length - paused;
  const row = (g) => [g.id, goalMarkup(g)];
  $('goalsCount').textContent = [active && active + ' active', paused && paused + ' paused']
    .filter(Boolean)
    .join(' · ');
  $('slots').textContent = overview.running + ' of ' + overview.capacity + ' agent slots in use';
  sync($('goalRows'), open.map(row));
  $('noGoals').hidden = overview.goals.length > 0;
  $('firstGoal').hidden = !canChange();
  $('doneToggle').hidden = !done.length;
  paint(
    $('doneToggle'),
    '<svg class="chevron" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10"><path d="M3.5 2l3 3-3 3"/></svg>Done goals (' +
      done.length +
      ')',
  );
  const show = $('doneToggle').getAttribute('aria-expanded') === 'true';
  $('doneRows').hidden = !show || !done.length;
  sync($('doneRows'), show ? done.map(row) : []);
}
$('doneToggle').onclick = () => {
  const open = $('doneToggle').getAttribute('aria-expanded') !== 'true';
  $('doneToggle').setAttribute('aria-expanded', open);
  renderGoals();
};
function renderCommand() {
  if (!overview || pressing()) return;
  renderInbox();
  renderAccounts();
  renderGoals();
}
document.addEventListener('keydown', (e) => {
  if (mode !== 'command' || e.metaKey || e.ctrlKey || e.altKey || e.isComposing) return;
  if (e.target.closest('input, textarea, select, dialog') || document.querySelector('dialog[open]'))
    return;
  const all = [...$('inbox').children],
    card = document.activeElement.closest('.card'),
    step = { j: 1, ArrowDown: 1, k: -1, ArrowUp: -1 }[e.key.length === 1 ? e.key.toLowerCase() : e.key];
  if (step && all.length) {
    e.preventDefault();
    const next = all[card ? Math.max(0, Math.min(all.indexOf(card) + step, all.length - 1)) : 0];
    next.focus({ preventScroll: true });
    next.scrollIntoView({ block: 'nearest' });
  } else if (card && /^[1-9]$/.test(e.key) && !e.repeat) {
    const options = card.querySelectorAll('.option');
    const b = options.length ? options[e.key - 1] : e.key === '1' && card.querySelector('[data-do]');
    if (b) b.click();
  } else if (e.key === 'Enter' && document.activeElement === card) {
    const input = card?.querySelector('input');
    if (!input) return;
    e.preventDefault();
    input.focus();
  }
});

/* One goal */

const LIMIT = 20;
let board = null,
  openTask = 0,
  reveal = 0,
  full = null,
  fetching = '',
  side = 'activity',
  briefOpen = false,
  goalAsked = 0,
  goalShown = 0;
const unfolded = new Set();
function showGoal() {
  board = full = null;
  openTask = reveal = 0;
  fetching = '';
  side = 'activity';
  briefOpen = false;
  unfolded.clear();
  $('taskGroups').replaceChildren();
  $('goalBody').hidden = $('goalGone').hidden = true;
  $('goalView').scrollTop = 0;
}
async function loadGoal() {
  const id = goalId,
    serial = ++goalAsked;
  try {
    const v = await api('goal', { id });
    if (id !== goalId || serial < goalShown) return;
    goalShown = serial;
    board = v;
  } catch (e) {
    if (id !== goalId || serial < goalShown) return;
    if (e.message !== 'Unknown goal') return disconnected();
    $('goalBody').hidden = true;
    $('goalGone').hidden = false;
    return;
  }
  renderGoal();
}
async function loadTask(n, updated) {
  const id = goalId,
    key = [id, n, updated].join(':');
  if (fetching === key) return;
  fetching = key;
  try {
    const { task } = await api('task', { id, n });
    if (id !== goalId || n !== openTask) return;
    full = task;
    renderGoal();
  } catch (e) {
    if (id === goalId) toast(e.message);
  } finally {
    if (fetching === key) fetching = '';
  }
}
const byNumber = (a, b) => a.n - b.n;
const groups = [
  ['needs', 'Needs you', ['asking', 'failed'], (a, b) => a.state.localeCompare(b.state) || byNumber(a, b)],
  ['proposed', 'Proposed', ['proposed'], byNumber],
  ['running', 'Running', ['running', 'checking'], byNumber],
  ['next', 'Up next', ['todo'], (a, b) => b.ready - a.ready || byNumber(a, b)],
  ['done', 'Done', ['done'], (a, b) => b.updated - a.updated || b.n - a.n],
  ['cancelled', 'Cancelled', ['cancelled'], byNumber],
];
const stateChips = {
  asking: ['s0', 'Question'],
  failed: ['s4', 'Failed'],
  proposed: ['s1', 'Proposed'],
  running: ['s1', 'Running'],
  checking: ['s1', 'In review'],
  todo: ['s3', 'Up next'],
  done: ['s2', 'Done'],
  cancelled: ['s3', 'Cancelled'],
};
function secondLine(t, closed) {
  switch (t.state) {
    case 'asking':
      return t.question;
    case 'failed':
      return t.feedback;
    case 'running': {
      const { machine } = t.runner;
      if (lostAt(t))
        return 'Lost contact with ' + machine + ' ' + ago(lostAt(t)) + '. The agent keeps working there.';
      return (
        'Running' +
        (machine ? ' on ' + machine : '') +
        ' · ' +
        (age(t.updated) === 'now' ? 'just now' : age(t.updated))
      );
    }
    case 'checking':
      return t.landing ? 'Joining the work of the other tasks' : 'Being reviewed';
    case 'todo':
      return t.ready
        ? 'Ready to start'
        : 'Waits on ' +
            t.after
              .filter((n) => !closed.has(n))
              .map((n) => '#' + n)
              .join(', ');
    case 'done':
      return t.result;
    case 'proposed':
      return t.brief;
  }
  return '';
}
function taskChips(t) {
  const { runners } = board.goal;
  const runner = t.runner || (runners.length === 1 ? runners[0] : null);
  const waiting = ['todo', 'proposed'].includes(t.state);
  const [tone, label] =
    t.state === 'todo' && !t.ready
      ? ['s3', 'Waiting']
      : t.landing
        ? ['s1', 'Landing']
        : stateChips[t.state];
  return (
    (runner ? pill('s3', runnerName(runner)) : waiting ? pill('s3', 'Any') : '') +
    (t.kind === 'plan' ? pill('s3', 'Plan') : t.kind === 'review' ? pill('s3', 'Review') : '') +
    pill(tone, label)
  );
}
const offers = {
  asking: ['accept', 'cancel'],
  failed: ['retry', 'accept', 'cancel'],
  running: ['cancel'],
  checking: ['accept', 'cancel'],
  todo: ['cancel'],
  proposed: ['approve', 'cancel'],
  cancelled: ['retry'],
};
const verbNames = { retry: 'Retry', accept: 'Accept as done', cancel: 'Cancel task', approve: 'Approve' };
/** Feedback, with the output of a check as it was printed. */
function feedback(text) {
  if (!text) return '';
  const [, lead, output] = /^(The check failed[^:]*\(exit -?\d+\)): ([^]*)$/.exec(text) || [];
  return (
    '<div><h4 class="cap">Feedback</h4><div class="text">' +
    (lead ? esc(lead) + '<pre class="output">' + esc(output || 'No output') + '</pre>' : rich(text, '')) +
    '</div></div>'
  );
}
function taskBody(t) {
  if (full?.n !== t.n) return '<div class="taskBody"><p class="soft">Loading…</p></div>';
  const field = (name, text) =>
    text
      ? '<div><h4 class="cap">' + name + '</h4><div class="text">' + rich(text, '') + '</div></div>'
      : '';
  const acts = !canChange()
    ? ''
    : (t.state === 'asking' ? optionButtons(t.options) + answerForm(t.title) : '') +
      (offers[t.state] || [])
        .map((v) =>
          actButton(
            v,
            v === 'accept' && t.state === 'checking'
              ? 'Accept without ' + (t.landing ? 'check' : 'review')
              : verbNames[v],
            v === 'approve' ? 'primary' : '',
          ),
        )
        .join('');
  // Work that waits for a decision has not landed, so its changes are shown from its own branch.
  const changed = full.commit || ['checking', 'failed', 'asking'].includes(t.state);
  const visit =
    (board.goal.isolate && t.kind === 'work' && changed ? actButton('diff', 'Show changes') : '') +
    (full.session ? actButton('transcript', 'Open transcript') : '');
  return (
    '<div class="taskBody">' +
    field('Brief', full.brief) +
    field('Result', full.result) +
    feedback(full.feedback) +
    field('Question', full.question) +
    field('Answer', full.answer) +
    (full.attempts ? '<p class="soft">Attempts: ' + full.attempts + '</p>' : '') +
    (acts || visit ? '<div class="acts">' + acts + visit + '</div>' : '') +
    '</div>'
  );
}
function taskMarkup(t, closed) {
  const open = t.n === openTask,
    // The open task shows these texts in full below.
    line = open && !['running', 'checking', 'todo'].includes(t.state) ? '' : secondLine(t, closed);
  return (
    '<li class="task" tabindex="-1"><button class="taskHead" data-open="' +
    t.n +
    '" aria-expanded="' +
    open +
    '"><span class="num">#' +
    t.n +
    '</span><span class="taskText"><strong>' +
    esc(t.title) +
    '</strong>' +
    (line ? '<span class="line' + (t.state === 'asking' ? ' ask' : lostAt(t) ? ' whole' : '') + '">' + esc(line) + '</span>' : '') +
    '</span><span class="taskChips">' +
    taskChips(t) +
    '</span></button>' +
    (open
      ? taskBody(t)
      : t.state === 'asking' && t.options.length && canChange()
        ? '<div class="taskBody"><div class="acts">' + optionButtons(t.options) + '</div></div>'
        : '') +
    '</li>'
  );
}
function renderGroups() {
  const closed = new Set(
    board.tasks.filter((t) => ['done', 'cancelled'].includes(t.state)).map((t) => t.n),
  );
  const filled = groups
    .map(([id, name, states, order]) => ({
      id,
      name,
      tasks: board.tasks.filter((t) => states.includes(t.state)).sort(order),
    }))
    .filter((g) => g.tasks.length);
  sync(
    $('taskGroups'),
    filled.map((g) => [
      g.id,
      '<section class="taskGroup panel" aria-label="' +
        g.name +
        '"><div class="groupHead"></div><ul></ul></section>',
    ]),
  );
  for (const { id, name, tasks } of filled) {
    const [head, list] = $('taskGroups').querySelector('[data-key="' + id + '"]').children;
    const limit =
      id === 'cancelled' && !unfolded.has('cancelled:open')
        ? 0
        : unfolded.has(id)
          ? tasks.length
          : id === 'done'
            ? 10
            : LIMIT;
    const rows = tasks.slice(0, limit);
    // The open task stays visible wherever it is.
    const opened = tasks.indexOf(tasks.find((t) => t.n === openTask));
    if (opened >= limit) rows.push(tasks[opened]);
    const fold = (what, label, open) =>
      '<button class="quiet" data-key="' +
      what +
      '" data-fold="' +
      what +
      '"' +
      (open === undefined ? '' : ' aria-expanded="' + open + '"') +
      '>' +
      label +
      '</button>';
    if (!head.dataset.busy)
      paint(
        head,
        '<h2 class="cap">' +
          name +
          '</h2><span class="count">' +
          tasks.length +
          '</span><span class="groupActs">' +
          (id === 'proposed' && canChange()
            ? actButton('reject-plan', 'Reject all') + actButton('approve-plan', 'Approve all', 'primary')
            : '') +
          (limit && tasks.length > limit ? fold(id, 'Show all ' + tasks.length) : '') +
          (id === 'cancelled' ? fold('cancelled:open', limit ? 'Hide' : 'Show', !!limit) : '') +
          '</span>',
      );
    sync(
      list,
      rows.map((t) => [String(t.n), taskMarkup(t, closed)]),
    );
  }
}
function renderHead() {
  const g = board.goal,
    c = g.counts;
  if ($('goalHead').dataset.busy) return;
  const [tone, label] = { active: ['s2', 'Active'], paused: ['s3', 'Paused'], done: ['s3', 'Done'] }[
    g.state
  ];
  const { changes: changed } = board,
    open = changed?.files && !changed.merged && g.base && canChange(),
    ready = open && g.finished;
  const setup = [
    joined([...new Set(g.runners.map(runnerName))]),
    g.write ? 'edits allowed' : 'read-only',
    g.isolate ? 'each task in its own copy' : '',
    g.write && g.check ? 'every task checked' : '',
    g.review ? 'every task reviewed' : '',
  ];
  paint(
    $('goalHead'),
    '<nav class="crumb" aria-label="Breadcrumb"><a href="#/command" data-key="crumb">Goals</a> <i aria-hidden="true">›</i></nav><div class="goalTitle"><h1>' +
      esc(g.title) +
      '</h1><div class="goalActs">' +
      pill(tone, label) +
      waitPill(g) +
      (changed?.merged ? pill('s2', 'Merged') : '') +
      (open ? actButton('merge', 'Merge into ' + esc(g.base), ready ? 'primary' : '') : '') +
      (canChange()
        ? (g.state === 'active'
            ? actButton('paused', 'Pause')
            : g.state === 'paused'
              ? actButton('active', 'Resume')
              : '') +
          (g.state === 'done' ? actButton('active', 'Reopen') : actButton('done', 'Mark done')) +
          actButton('settings', 'Settings') +
          actButton('add-task', 'Add task', ready ? '' : 'primary')
        : '') +
      '</div></div>' +
      bar(g) +
      '<div class="stats"><b>' +
      c.done +
      ' of ' +
      live(g) +
      ' done</b><span>' +
      c.running +
      ' running of ' +
      g.maxAgents +
      ' allowed</span>' +
      (changed?.files ? actButton('diff', changeText(changed), 'quiet') : '') +
      (g.needs ? '<span class="s0">' + plural(g.needs, 'needs you', 'need you') + '</span>' : '') +
      (g.doneHour ? '<span>' + g.doneHour + ' finished in the last hour</span>' : '') +
      '<span>' +
      esc(setup.filter(Boolean).join(' · ')) +
      '</span></div>' +
      (g.brief
        ? '<div><p id="briefText" class="' +
          (briefOpen ? '' : 'clamp') +
          '">' +
          esc(g.brief) +
          '</p><button class="quiet" id="briefToggle" data-key="brief" aria-controls="briefText" aria-expanded="' +
          briefOpen +
          '">' +
          (briefOpen ? 'Hide brief' : 'Show brief') +
          '</button></div>'
        : ''),
  );
  fill($('goalHead'));
  fitBrief();
}
// The toggle is only useful for a brief that does not fit.
function fitBrief() {
  const text = $('briefText');
  if (text) $('briefToggle').hidden = !briefOpen && text.scrollHeight <= text.clientHeight + 1;
}
window.addEventListener('resize', fitBrief);
const leads = {
  'goal.created': () => 'Goal created.',
  'goal.state': (e) => e.text + '.',
  'goal.finished': () => 'Goal finished.',
  'goal.merged': (e) => e.text + '.',
  'plan.proposed': () => 'Plan proposed.',
  'plan.approved': () => 'Plan approved.',
  'plan.rejected': () => 'Plan rejected.',
  'task.added': (e) => '#' + e.task + ' added.',
  'task.started': (e) => '#' + e.task + ' started.',
  'task.done': (e) => '#' + e.task + ' done.',
  'task.asked': (e) => '#' + e.task + ' asked a question.',
  'task.answered': (e) => '#' + e.task + ' answered.',
  'task.retry': (e) => '#' + e.task + ' will be tried again.',
  'task.returned': (e) => '#' + e.task + ' is back in the queue.',
  'task.limited': (e) => '#' + e.task + ' paused at a usage limit.',
  'task.failed': (e) => '#' + e.task + ' gave up.',
  'task.cancelled': (e) => '#' + e.task + ' cancelled.',
  note: (e) => 'Note from #' + e.task + ':',
};
function renderSide() {
  const { events, notes } = board,
    activity = side === 'activity';
  const row = (lead, text, at) =>
    '<li><span class="entryText"><strong>' +
    esc(lead) +
    '</strong> ' +
    rich(text, '') +
    '</span><small>' +
    esc(ago(at, true)) +
    '</small></li>';
  $('notesTab').textContent = 'Shared notes · ' + notes.length;
  for (const [id, on] of [
    ['activityTab', activity],
    ['notesTab', !activity],
  ]) {
    $(id).setAttribute('aria-selected', on);
    $(id).tabIndex = on ? 0 : -1;
    if (on) $('sidePanel').setAttribute('aria-labelledby', id);
  }
  sync(
    $('sideList'),
    activity
      ? events.map((e) => [
          'e' + e.id,
          row((leads[e.kind] || (() => e.kind))(e), ['goal.state', 'goal.merged'].includes(e.kind) ? '' : e.text, e.at),
        ])
      : notes.map((n, i) => ['n' + i, row(n.task ? '#' + n.task : 'Note', n.text, n.at)]).reverse(),
  );
  const count = activity ? events.length : notes.length;
  $('sideNote').textContent = count === 200 ? 'Showing the latest 200.' : count ? '' : 'Nothing yet.';
}
function renderGoal() {
  if (!board || mode !== 'goal' || pressing()) return;
  $('goalGone').hidden = true;
  $('goalBody').hidden = false;
  const task = board.tasks.find((t) => t.n === openTask);
  if (task && (full?.n !== task.n || full.updated !== task.updated)) loadTask(task.n, task.updated);
  renderHead();
  renderGroups();
  renderSide();
  const head = reveal && $('taskGroups').querySelector('[data-open="' + reveal + '"]');
  if (!head) return;
  reveal = 0;
  head.focus({ preventScroll: true });
  head.scrollIntoView({ block: 'center' });
}
const goalTarget = () => ({
  goal: goalId,
  goalTitle: board.goal.title,
  base: board.goal.base,
  cwd: board.goal.cwd,
});
listen($('goalHead'), () => [$('goalHead'), goalTarget()]);
listen($('taskGroups'), (b) => {
  const row = b.closest('.task');
  if (!row) return [b.closest('.groupHead'), goalTarget()];
  const t = board.tasks.find((t) => t.n === Number(row.dataset.key));
  return [row, { ...goalTarget(), n: t.n, title: t.title, session: full?.n === t.n ? full.session : '' }];
});
$('goalHead').addEventListener('click', (e) => {
  if (e.target.id !== 'briefToggle') return;
  briefOpen = !briefOpen;
  renderHead();
});
$('taskGroups').addEventListener('click', (e) => {
  const b = e.target.closest('[data-open], [data-fold]');
  if (!b) return;
  if (b.dataset.open) {
    const n = Number(b.dataset.open);
    openTask = openTask === n ? 0 : n;
    // Drop a half-typed answer with the row that is being closed or left.
    for (const i of $('taskGroups').querySelectorAll('input')) i.value = '';
  } else if (!unfolded.delete(b.dataset.fold)) unfolded.add(b.dataset.fold);
  renderGoal();
});
for (const id of ['activityTab', 'notesTab']) {
  $(id).onclick = () => {
    side = id === 'activityTab' ? 'activity' : 'notes';
    renderSide();
  };
  $(id).onkeydown = (e) => {
    if (!['ArrowLeft', 'ArrowRight'].includes(e.key)) return;
    const other = $(id === 'activityTab' ? 'notesTab' : 'activityTab');
    other.click();
    other.focus();
  };
}

/* What changed */

const LONG = 2000;
let diffAsked = 0,
  diffFiles = [];
/** The files of a unified diff: {name, note, added, removed, lines}. */
function parseDiff(text) {
  const files = [];
  let file = null,
    inside = false;
  const bare = (name) => name.replace(/\t$/, '').replace(/^"(.*)"$/, '$1');
  for (const line of text.replace(/\n$/, '').split('\n')) {
    if (line.startsWith('diff --git ')) {
      // Both names are the same here unless a later line says otherwise.
      const names = line.slice(11);
      file = { name: names.slice(2, (names.length - 1) / 2), note: '', added: 0, removed: 0, lines: [] };
      files.push(file);
      inside = false;
      continue;
    }
    if (!file) continue;
    inside ||= line.startsWith('@@');
    if (inside) {
      if (line[0] === '+') file.added++;
      if (line[0] === '-') file.removed++;
      file.lines.push(line);
      continue;
    }
    const [, key, value] =
      /^(\+\+\+|new file|deleted file|rename from|rename to|Binary files)(?: (.*))?$/.exec(line) || [];
    if (key === '+++' && value !== '/dev/null') file.name = bare(value).replace(/^b\//, '');
    if (key === 'rename to') file.name = bare(value);
    if (key === 'rename from') file.note = 'renamed from ' + bare(value);
    if (key === 'new file') file.note = 'new';
    if (key === 'deleted file') file.note = 'deleted';
    if (key === 'Binary files') file.note = [file.note, 'binary'].filter(Boolean).join(', ');
  }
  return files;
}
const lineTone = { '+': 'plus', '-': 'minus', '@': 'hunk' };
const counts = (f) =>
  '<span class="counts"><span class="plus">+' +
  f.added +
  '</span> <span class="minus">−' +
  f.removed +
  '</span></span>';
/** Fill a file that is open. A long diff would otherwise cost thousands of elements at once. */
function fillFile(el) {
  const box = el.querySelector('.code');
  if (!el.open || box.firstChild) return;
  const { lines } = diffFiles[el.dataset.file];
  box.innerHTML = lines.length
    ? '<pre>' +
      lines.map((l) => '<span class="' + (lineTone[l[0]] || '') + '">' + esc(l) + '\n</span>').join('') +
      '</pre>'
    : '<p class="soft">No text to show.</p>';
}
async function openDiff(id, n, title) {
  const serial = ++diffAsked;
  $('diffTitle').textContent = title;
  $('diffStat').textContent = 'Loading…';
  $('diffFiles').replaceChildren();
  $('diffText').replaceChildren();
  $('diffDialog').showModal();
  let v;
  try {
    v = await api('goal-diff', n ? { id, n } : { id });
  } catch (e) {
    if (serial === diffAsked) $('diffStat').textContent = e.message;
    return;
  }
  if (serial !== diffAsked) return;
  diffFiles = parseDiff(v.diff);
  const sum = (key) => diffFiles.reduce((n, f) => n + f[key], 0),
    long = diffFiles.reduce((n, f) => n + f.lines.length, 0) > LONG;
  $('diffStat').textContent = v.clipped
    ? 'This change is too long to show in full. These are its first ' + plural(diffFiles.length, 'file') + '.'
    : diffFiles.length
      ? changeText({ files: diffFiles.length, added: sum('added'), removed: sum('removed') })
      : 'No changes.';
  $('diffFiles').innerHTML = diffFiles
    .map((f, i) => '<button data-to="' + i + '"><span>' + esc(f.name) + '</span>' + counts(f) + '</button>')
    .join('');
  $('diffText').innerHTML = diffFiles
    .map(
      (f, i) =>
        '<details class="file" data-file="' +
        i +
        '"' +
        (long ? '' : ' open') +
        '><summary><span class="path">' +
        esc(f.name) +
        (f.note ? ' <small>' + esc(f.note) + '</small>' : '') +
        '</span>' +
        counts(f) +
        '</summary><div class="code" tabindex="0" role="region" aria-label="Changes in ' +
        esc(f.name) +
        '"></div></details>',
    )
    .join('');
  for (const el of $('diffText').children) {
    fillFile(el);
    el.ontoggle = () => fillFile(el);
  }
}
$('diffFiles').onclick = (e) => {
  const b = e.target.closest('[data-to]');
  if (!b) return;
  const el = $('diffText').children[b.dataset.to];
  el.open = true;
  fillFile(el);
  el.scrollIntoView({ block: 'start' });
  el.querySelector('summary').focus({ preventScroll: true });
};

/* Dialogs */

async function submit(button, error, work) {
  if (button.disabled) return;
  button.disabled = true;
  error.textContent = '';
  try {
    await work();
  } catch (e) {
    error.textContent = e.message;
  } finally {
    button.disabled = false;
  }
}
let edited = null,
  before = '',
  reviewTouched = false,
  draft = {};
const drafted = ['goalName', 'goalBrief', 'goalTasks'];
const readRunners = () =>
  [...$('runnerRows').children].flatMap((row) => {
    const [tick, model] = row.querySelectorAll('input');
    if (!tick.checked || tick.disabled) return [];
    const { agent, profile, machine } = tick.dataset;
    return [{ agent, profile, model: model.value.trim(), machine }];
  });
// Whether the folder can be sent to other machines. Unknown counts as yes, since the server checks.
let repository = true,
  folderAsked = 0;
async function checkFolder(cwd) {
  const serial = ++folderAsked;
  if (!overview?.machines.length) return;
  try {
    const v = await api('folder', { cwd });
    if (serial === folderAsked) repository = v.repository;
  } catch {
    return;
  }
  showAway();
}
/** Say why an agent on another machine cannot be chosen. */
function showAway() {
  const apart = edited?.started ? edited.isolate : $('goalIsolate').checked;
  const why = !repository
    ? 'needs a folder in a Git repository'
    : $('goalWrite').checked && !apart
      ? 'needs an own copy for each task'
      : '';
  for (const note of $('runnerRows').querySelectorAll('.away')) {
    const parts = note.closest('.runnerRow').querySelectorAll('input');
    for (const input of parts) input.disabled = !!why || !parts[0].dataset.agent;
    note.textContent = [note.dataset.state, why].filter(Boolean).join(' · ');
  }
}
/** The settings of `goal`, or a new goal without one. */
function openGoalDialog(goal = null) {
  edited = goal;
  const machines = overview?.machines || [];
  const options = [
    { agent: 'Codex', profile: '', machine: '' },
    ...(settings.profiles || ['']).map((profile) => ({ agent: 'Claude Code', profile, machine: '' })),
    ...machines.flatMap((m) =>
      m.agents.length
        ? m.agents.flatMap((agent) =>
            (agent === 'Codex' ? [''] : m.profiles.map((p) => p.path)).map((profile) => ({
              agent,
              profile,
              machine: m.name,
            })),
          )
        : // It never answered, so its agents are not known.
          [{ agent: '', profile: '', machine: m.name }],
    ),
  ];
  $('runnerRows').innerHTML = options
    .map((r) => {
      const used = goal?.runners.find(
        (x) => x.agent === r.agent && x.profile === r.profile && x.machine === r.machine,
      );
      const name = r.agent ? runnerName(r) : 'Agents on ' + r.machine;
      const { state } = machineOf(r.machine) || {};
      return (
        '<div class="runnerRow"><label class="check"><input type="checkbox" data-agent="' +
        esc(r.agent) +
        '" data-profile="' +
        esc(r.profile) +
        '" data-machine="' +
        esc(r.machine) +
        '"' +
        // Work leaves this computer only when it is asked to.
        ((goal ? used : !r.machine) ? ' checked' : '') +
        ' /><span>' +
        esc(name) +
        (r.machine
          ? ' <small class="away" data-state="' +
            (state === 'connected' ? '' : machineStates[state][1].toLowerCase()) +
            '"></small>'
          : '') +
        '</span></label><input aria-label="Model for ' +
        esc(name) +
        '" placeholder="Model (optional)" maxlength="120" value="' +
        esc(used?.model) +
        '" /></div>'
      );
    })
    .join('');
  $('awayHelp').hidden = !machines.length;
  $('goalDialogTitle').textContent = goal ? 'Goal settings' : 'New goal';
  $('saveGoal').textContent = goal ? 'Save' : 'Create goal';
  $('goalName').value = goal ? goal.title : draft.goalName || '';
  $('goalBrief').value = goal ? goal.brief : draft.goalBrief || '';
  $('goalTasks').value = draft.goalTasks || '';
  $('goalFolder').value = goal ? '' : defaultFolder();
  $('goalFolder').required = !goal;
  $('goalRoot').textContent = 'Workspace root · ' + settings.root;
  $('goalAgents').value = goal ? goal.maxAgents : 4;
  $('goalWrite').checked = !!goal?.write;
  $('goalIsolate').checked = goal?.write ? goal.isolate : true;
  $('goalCheck').value = goal?.check || '';
  $('goalCommands').value = goal?.commands.join('\n') || '';
  $('isolateField').hidden = $('isolateHelp').hidden = !!goal?.started;
  $('isolateFixed').hidden = !goal?.started;
  $('isolateFixed').textContent = goal?.isolate
    ? 'Each task works in its own copy (Git worktree). Work collects on the branch ' + goal.branch + '.'
    : 'All tasks work directly in the folder.';
  repository = true;
  showCopy();
  before = JSON.stringify(readRunners());
  if (!goal?.repository) checkFolder(goal ? goal.cwd : $('goalFolder').value.trim());
  $('goalReview').checked = goal ? goal.review : readRunners().length > 1;
  reviewTouched = !!goal;
  $('folderField').hidden = $('startField').hidden = !!goal;
  $('startPlan').checked = true;
  $('ownTasks').hidden = true;
  $('goalError').textContent = '';
  $('goalDialog').showModal();
}
$('newGoal').onclick = $('firstGoal').onclick = () => openGoalDialog();
$('goalDialog').onclose = () => {
  if (!edited) draft = Object.fromEntries(drafted.map((id) => [id, $(id).value]));
};
$('runnerRows').onchange = () => {
  if (!reviewTouched) $('goalReview').checked = readRunners().length > 1;
};
function showCopy() {
  $('copyField').hidden = !$('goalWrite').checked;
  showAway();
}
$('goalWrite').onchange = $('goalIsolate').onchange = showCopy;
let folderTimer;
$('goalFolder').oninput = () => {
  clearTimeout(folderTimer);
  folderTimer = setTimeout(() => checkFolder($('goalFolder').value.trim()), 250);
};
$('goalReview').onchange = () => (reviewTouched = true);
$('startPlan').onchange = $('startTasks').onchange = () => {
  $('ownTasks').hidden = $('startPlan').checked;
};
$('goalForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveGoal'), $('goalError'), async () => {
    const runners = readRunners();
    if (!runners.length) throw Error('Choose at least one agent.');
    const data = {
      title: $('goalName').value.trim(),
      brief: $('goalBrief').value,
      maxAgents: Number($('goalAgents').value),
      write: $('goalWrite').checked,
      review: $('goalReview').checked,
      check: $('goalCheck').value.trim(),
      commands: $('goalCommands')
        .value.split('\n')
        .map((c) => c.trim())
        .filter(Boolean),
    };
    if (!edited?.started) data.isolate = data.write && $('goalIsolate').checked;
    if (edited) {
      // Runners this dialog cannot show stay as they are, unless the rows were changed.
      if (JSON.stringify(runners) !== before) data.runners = runners;
      await goalAction('update', { id: edited.id, ...data });
      $('goalDialog').close();
      await reload();
      return;
    }
    const plan = $('startPlan').checked;
    const tasks = $('goalTasks')
      .value.split('\n')
      .map((title) => ({ title: title.trim() }))
      .filter((t) => t.title);
    if (!plan && !tasks.length) throw Error('Enter at least one task.');
    const { id } = await goalAction('create', {
      ...data,
      runners,
      cwd: $('goalFolder').value.trim(),
      plan,
      tasks: plan ? [] : tasks,
    });
    for (const field of drafted) $(field).value = '';
    $('goalDialog').close();
    go('#/goal/' + id);
  });
};
let taskGoal = '';
function openTaskDialog(goal) {
  taskGoal = goal;
  $('taskForm').reset();
  $('taskError').textContent = '';
  $('taskDialog').showModal();
}
$('taskForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveTask'), $('taskError'), async () => {
    const after = $('taskAfter').value.split(/[\s,]+/).filter(Boolean);
    if (after.some((n) => !/^#?\d+$/.test(n)))
      throw Error('Enter task numbers separated by commas, for example 3, 5.');
    await goalAction('add-task', {
      id: taskGoal,
      title: $('taskName').value.trim(),
      brief: $('taskBrief').value,
      after: after.map((n) => Number(n.replace('#', ''))),
    });
    $('taskDialog').close();
    await reload();
  });
};
let machineEdited = null;
/** The slots of `machine`, or a new machine without one. */
function openMachineDialog(machine = null) {
  machineEdited = machine;
  $('machineTitle').textContent = machine ? 'Slots on ' + machine.name : 'Add machine';
  $('saveMachine').textContent = machine ? 'Save' : 'Add machine';
  $('aliasField').hidden = $('machineHelp').hidden = !!machine;
  $('machineName').required = !machine;
  $('machineName').value = '';
  $('machineSlots').value = machine ? machine.slots : 4;
  $('machineError').textContent = '';
  $('machineDialog').showModal();
  if (machine) $('machineSlots').focus();
}
$('addMachine').onclick = () => openMachineDialog();
$('machineForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveMachine'), $('machineError'), async () => {
    await goalAction(machineEdited ? 'update-machine' : 'add-machine', {
      name: machineEdited ? machineEdited.name : $('machineName').value.trim(),
      slots: Number($('machineSlots').value),
    });
    $('machineDialog').close();
    await loadOverview();
  });
};

/* Start */

function tick() {
  if (document.hidden || mode === 'sessions') return;
  loadOverview();
  if (mode === 'goal') loadGoal();
  // Sessions are read once here, or until the first index is complete.
  if (!settings.root || settings.scanning) refresh();
}
function returned() {
  if (document.hidden) return;
  checkAway();
  if (mode === 'sessions') loadOverview();
  else tick();
}
document.addEventListener('visibilitychange', returned);
window.addEventListener('focus', returned);
checkAway();
route();
loadOverview();
setInterval(tick, 2000);
