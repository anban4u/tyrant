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
/** A command as it is, with every sign that would not be seen by its number. */
const visible = (text) =>
  text.replace(
    /[\p{Cc}\p{Cf}\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2060-\u206f\u2800\u3164\ufe00-\ufe0f\uffa0\ufff0-\ufffb\u{e0000}-\u{e0fff}]|[^\S ]/gu,
    (c) => '⟨U+' + c.codePointAt(0).toString(16).toUpperCase().padStart(4, '0') + '⟩',
  );
/** What agents may do, in the words for a goal that has not started or for one that has. */
const reach = (g, edits) => (g.write ? edits : g.commands.length || g.inherits?.length ? 'read-only, but may run commands' : 'read-only');
/** Everything that a goal runs without asking: [what it is, the commands]. */
const runsOf = (g) =>
  [
    [g.write ? 'Check after each task' : 'Check, once edits are allowed', g.check ? [g.check] : []],
    [g.write ? 'May run without asking' : 'Read-only, but may run', g.commands],
    ['May run, like all goals of its vision', g.inherits || []],
  ].filter(([, all]) => all.length);
/** What done means: the aims, each with what the last test said about it. */
const aimsOf = (g) => g.watch?.aims || g.aims || [];
function aimsMarkup(g, ask = [], only = false) {
  const seen = new Map((g.watch?.results || []).map((r) => [r.aim, r]));
  const row = (a, i) => {
    const r = seen.get(i),
      by = a.taste ? 'You judge' : '';
    return (
      '<li class="' +
      (r ? (r.met ? 'met' : 'short') : '') +
      '"><span class="mark" aria-hidden="true">' +
      (r ? (r.met ? '✓' : '✗') : '○') +
      '</span><span>' +
      (r ? '<span class="sr">' + (r.met ? 'Met: ' : 'Not met: ') + '</span>' : '') +
      inline(a.text) +
      (a.text && a.command ? ' ' : '') +
      (a.command ? '<code>' + esc(visible(a.command)) + '</code>' + (a.text ? '' : ' passes') + (a.live ? ' once merged' : '') : '') +
      (by && !only ? ' <small>' + by + '</small>' : '') +
      '</span>' +
      (r?.text ? '<small>' + words(r.text) + '</small>' : '') +
      (ask.includes(i)
        ? '<input data-aim="' + i + '" maxlength="4000" autocomplete="off" aria-label="What is missing: ' + esc(a.text) + '" placeholder="What is missing? Leave empty if it is met" />'
        : '') +
      '</li>'
    );
  };
  const all = aimsOf(g).map((a, i) => (!only || ask.includes(i) ? row(a, i) : ''));
  return all.length ? '<ul class="aims">' + all.join('') + '</ul>' : '';
}
const runsMarkup = (g, more = []) =>
  '<dl class="runs">' +
  [...runsOf(g).map(([name, all]) => [name, all, 'code']), ...more]
    .map(
      ([name, all, tag = 'span']) =>
        '<dt>' + name + ':</dt>' + all.map((c) => '<dd><' + tag + '>' + esc(visible(c)) + '</' + tag + '></dd>').join(''),
    )
    .join('') +
  '</dl>';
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
/** A folder as the human knows it: below the workspace root, or in full. */
const folderName = (cwd) =>
  cwd === settings.root
    ? cwd.split('/').filter(Boolean).at(-1) || cwd
    : cwd.startsWith(settings.root + '/')
      ? cwd.slice(settings.root.length + 1)
      : cwd;
const menu = (label, items) =>
  items
    ? '<details class="menu"><summary data-key="menu" aria-label="' +
      label +
      '">' +
      DOTS +
      '</summary><div class="menuBody">' +
      items +
      '</div></details>'
    : '';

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
  [...el.querySelectorAll('input')].some(
    (i) => (i.type === 'checkbox' ? i.checked : i.value) || i === document.activeElement,
  );
function empty(el) {
  for (const i of el.querySelectorAll('input'))
    if (i.type === 'checkbox') i.checked = false;
    else {
      i.value = '';
      if (i.matches('.answer input')) limitRemember(i);
    }
}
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
      // What is hidden cannot take the focus.
      if (el.matches('.open')) made.classList.add('open');
      if (el.querySelector('details[open]')) made.querySelector('details')?.setAttribute('open', '');
      const active = document.activeElement;
      const twin =
        el === active
          ? made
          : el.contains(active) &&
            // The text of a summary counts what it folds.
            (active.matches('summary')
              ? made.querySelector('summary')
              : [...made.querySelectorAll('a, button')].find((b) =>
                  active.dataset.key ? b.dataset.key === active.dataset.key : b.textContent === active.textContent,
                ));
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

/* Where we are: #/command, #/goal/ID or #/sessions. An empty hash is the default place.
   #/goal/ID/12 opens a task there, and #/goal/ID/assumptions that tab. */

let goalId = '',
  goalPart = '';
function place() {
  const [, name, id = '', part = ''] =
    /^#\/(command|sessions|goal(?=\/))(?:\/([\w-]+))?(?:\/(\d+|assumptions))?$/.exec(location.hash) || [];
  if (name) return name === 'goal' ? [name, id, part] : [name, '', ''];
  if (!overview) return null;
  return [overview.goals.length || overview.inbox.length ? 'command' : 'sessions', '', ''];
}
function showPart() {
  if (goalPart === 'assumptions') side = 'assumptions';
  else if (goalPart) openTask = reveal = Number(goalPart);
}
/** The human went on from what the address names, so the same link leads there again. */
function leavePart() {
  if (!goalPart) return;
  goalPart = '';
  history.replaceState(null, '', '#/goal/' + goalId);
}
function route() {
  const next = place();
  if (!next) return;
  if (next[0] === mode && next[1] === goalId) {
    if (next[2] === goalPart) return;
    goalPart = next[2];
    showPart();
    return renderGoal();
  }
  const left = document.activeElement;
  [mode, goalId, goalPart] = next;
  // It is about the goal that was here.
  $('shareDialog').close();
  $('library').hidden = mode !== 'sessions';
  $('command').hidden = mode !== 'command';
  $('goalView').hidden = mode !== 'goal';
  for (const a of $('modes').children) {
    const active = (a.hash === '#/sessions') === (mode === 'sessions');
    if (active) a.setAttribute('aria-current', 'page');
    else a.removeAttribute('aria-current');
  }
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
    showPart();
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
  noteCards();
  renderAccounts();
  // A goal needs a vision to lead to.
  $('newGoal').hidden = !overview.goals.some((g) => !g.vision && g.state !== 'done');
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
/** The tasks behind a card. A list that is cut off stands for everything that shares the card. */
const members = (t) =>
  !(t.count > 1) ? { n: t.n } : t.count > t.tasks.length ? { n: t.n, all: true, key: t.key } : { ns: t.tasks };
const about = (action) => (t) => goalAction(action, { id: t.goal, ...members(t) });
/** The same, but files that are in no branch go only if the human says so. */
const closing = (action) => async (t) => {
  const data = { id: t.goal, ...members(t) };
  try {
    await goalAction(action, data);
  } catch (e) {
    if (!/They will be deleted\.$/.test(e.message)) throw e;
    if (confirm(e.message + ' Go on?')) await goalAction(action, { ...data, discard: true });
  }
};
const setState = (state) => (t) => goalAction('state', { id: t.goal, state });
/** What the human wrote about the aims of a card. */
const missingIn = (el) =>
  [...el.querySelectorAll('[data-aim]')].flatMap((i) =>
    i.value.trim() ? { aim: Number(i.dataset.aim), text: i.value.trim() } : [],
  );
const decideApproval = (action) => (t) =>
  api('action', { action, id: t.session, version: t.version, request: crypto.randomUUID() });
const changes = {
  // Everyone who asks the same by now gets the answer from a card.
  answer: (t, answer, remember) =>
    goalAction('answer', { id: t.goal, n: t.n, answer, remember, ...(t.key && { all: true, key: t.key }) }),
  'give-back': (t) =>
    goalAction('answer', { id: t.goal, n: t.n, answer: 'The human worked on this for a while. Go on from the files that are there.' }),
  permit: (t, answer, remember, el) => {
    const commands = [...el.querySelectorAll('[data-run]:checked')].map((b) => b.dataset.run);
    if (!commands.length) throw Error('Choose what it may run.');
    return goalAction('permit', {
      id: t.goal,
      n: t.n,
      commands,
      vision: !!el.querySelector('[data-everywhere]')?.checked,
      ...(t.key && { all: true, key: t.key }),
    });
  },
  retry: about('retry'),
  accept: closing('accept'),
  cancel: closing('cancel'),
  approve: (t) => goalAction('approve-plan', { id: t.goal, ns: [t.n] }),
  'approve-plan': (t) => goalAction('approve-plan', { id: t.goal }),
  'reject-plan': (t) => goalAction('reject-plan', { id: t.goal }),
  continue: (t) => goalAction('continue', { id: t.goal }),
  'stop-each': (t) => goalAction('stop-each', { id: t.goal }),
  active: setState('active'),
  paused: setState('paused'),
  // What did not land goes with the goal, but only if the human says so.
  done: async (t) => {
    try {
      await setState('done')(t);
    } catch (e) {
      if (!/did not land\.|They will be deleted\.$/.test(e.message)) throw e;
      if (confirm(e.message + ' Their branches will be deleted. Mark the goal done anyway?'))
        await goalAction('state', { id: t.goal, state: 'done', discard: true });
    }
  },
  discard: async (t) => {
    await goalAction('discard', { id: t.goal });
    if (t.goal === goalId && mode === 'goal') go('#/goal/' + board.goal.vision);
  },
  finish: async (t) => {
    const { unlanded } = await goalAction('finish', { ids: t.ids });
    if (unlanded) toast(plural(unlanded, 'goal has', 'goals have') + ' work that did not land and stayed open.');
  },
  // More than there are, however many the human added.
  'more-tasks': (t) =>
    goalAction('update', { id: t.goal, budget: Math.min(MOST, Math.max(t.budget, t.used) + 100) }),
  merge: (t) => goalAction('merge', { id: t.goal }),
  look: (t) => goalAction('look', { id: t.goal }),
  confirm: (t, answer, remember, el) => {
    if (missingIn(el).length) throw Error('You wrote what is missing. Choose “Not yet”, or remove it.');
    return goalAction('confirm', { id: t.goal });
  },
  short: (t, answer, remember, el) => {
    const missing = missingIn(el);
    if (!missing.length) throw Error('Say what is missing first.');
    return goalAction('confirm', { id: t.goal, missing });
  },
  'use-draft': (t) => goalAction('use-draft', { draft: t.draft }),
  'keep-agent': (t) => goalAction('keep-agent', { draft: t.draft }),
  allow: decideApproval('accept'),
  decline: decideApproval('decline'),
  'resume-account': ({ machine, agent, profile }) =>
    goalAction('resume-account', { machine, agent, profile }),
  'pause-machine': ({ name }) => goalAction('update-machine', { name, enabled: false }),
  'resume-machine': ({ name }) => goalAction('update-machine', { name, enabled: true }),
  'remove-machine': ({ name }) => goalAction('remove-machine', { name }),
};
/** Also the commands that verify its aims, which every other place shows with them. */
function allRuns(g) {
  const commands = aimsOf(g).flatMap((a) => a.command || []);
  return [...runsOf(g), ...(commands.length ? [['Has to pass', commands]] : [])];
}
/** What to ask before an action. Nothing is asked where the text is empty. */
const questions = {
  active: (t) =>
    t.suggested && allRuns(t).length
      ? 'Start “' +
        t.goalTitle +
        '”? This runs without asking again.\n' +
        allRuns(t)
          .map(([name, all]) => '\n' + name + ':\n' + all.map((c) => '  ' + visible(c) + '\n').join(''))
          .join('')
      : '',
  cancel: (t) =>
    (t.count > 1 ? 'Cancel these ' + t.count + ' tasks?' : 'Cancel the task “' + t.title + '”?') +
    (t.unlanded ? ' Work that did not land will be deleted.' : ''),
  'reject-plan': (t) => 'Reject all proposed tasks of “' + t.goalTitle + '”?',
  'stop-each': (t) => 'Stop here? The other ' + plural(t.rest, 'task') + ' will be cancelled.',
  discard: (t) => 'Discard the suggested goal “' + t.goalTitle + '”?',
  'remove-machine': (t) => 'Remove “' + t.name + '”? Goals that use only this machine need other agents then.' +
    // Running tasks prevent this, so what is left was cancelled.
    (t.running ? ' A cancelled agent may still be working there, and will not be stopped.' : ''),
  merge: (t) => 'Merge “' + t.goalTitle + '” into the branch ' + t.base + ' in ' + t.cwd + '?',
};
const visits = {
  folder: () => {
    openGoalDialog(board.goal);
    $('goalFolder').focus();
    $('goalFolder').select();
  },
  open: (t) => openGoal(t.goal),
  'open-task': (t) => openGoal(t.goal, t.n),
  'add-task': (t) => {
    openGoal(t.goal);
    openTaskDialog(t.goal);
  },
  correct: (t) => openTaskDialog(t.goal, t),
  settings: (t) =>
    mode === 'goal'
      ? openGoalDialog(board.goal)
      : api('goal', { id: t.goal }).then(
          ({ goal }) => openGoalDialog(goal),
          (e) => toast(e.message),
        ),
  duplicate: () =>
    ownWork().then(
      (work) => openGoalDialog(null, { ...board.goal, ...work }),
      (e) => toast(e.message),
    ),
  instruction: (t) => openEachDialog(t),
  'edit-draft': (t) => openLibrary({ id: t.agentId, how: t.how }),
  share: () => openShareDialog(),
  diff: (t) => openDiff(t.goal, t.n, t.n ? '#' + t.n + ' ' + t.title : t.goalTitle),
  session: (t) => openSession(t.session, 'all'),
  slots: (t) => openMachineDialog(t),
  transcript: (t) => openSession(t.session, 'workers'),
  terminal: (t) => openTerminal(goalId, t.n),
  resume: (t) => copyResume(t.n ? { id: t.goal || goalId, n: t.n } : { id: t.session }),
};
/** Whether the agent of a task can be shown in Rex. */
const inTerminal = (t) => settings.rex && canChange() && t.runner?.agent && !t.runner.machine;
const continueButton = (agent, running) =>
  canChange() && ['Claude Code', 'Codex'].includes(agent)
    ? actButton(
        'resume',
        'Continue in ' + agent,
        '',
        ' title="Copies the command for your terminal' + (running ? '. The agent works on until you run it' : '') + '"',
      )
    : '';
/** The command that goes on with a conversation. While an agent works there, the command stops it. */
async function copyResume(of) {
  try {
    const { command, stops } = await api('resume', of);
    await navigator.clipboard.writeText(command);
    toast((stops ? 'Copied. Once you run it in a terminal, the agent stops and you go on: ' : 'Copied. Paste it into any terminal: ') + command);
  } catch (e) {
    toast(e.message);
  }
}
async function openTerminal(id, n, session = '') {
  try {
    const r = await api('terminal', { id, n, session });
    if (!r.shown) toast('Opened in Rex, in the session “' + r.place + '”.');
  } catch (e) {
    toast(e.message);
  }
}
/** Run one action for the card, row or header `el`, which stays inactive until it is over. */
async function perform(el, t, verb, answer) {
  if (visits[verb]) return visits[verb](t);
  const question = questions[verb]?.(t);
  if (el.dataset.busy || (question && !confirm(question))) return;
  el.dataset.busy = 1;
  const active = document.activeElement,
    key = el.contains(active) ? active.dataset.key : '',
    remember = !!el.querySelector('.remember input')?.checked;
  if (el.contains(active) && el.tabIndex === -1 && el.hasAttribute('tabindex'))
    el.focus({ preventScroll: true });
  const parts = [...el.querySelectorAll('button, input')].filter((b) => !b.disabled);
  for (const b of parts) b.disabled = true;
  try {
    await changes[verb](t, answer, remember, el);
    empty(el);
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
const toolNames = { WebFetch: 'Read web pages', WebSearch: 'Search the web' };
/** What an agent was refused, for the human to allow. What builds and tests is chosen already. */
function blocked(t, goal) {
  if (!t.denied?.length) return '';
  const own = overview?.goals.find((g) => g.id === goal),
    vision = overview?.goals.find((g) => g.id === own?.vision);
  return (
    '<fieldset class="blocked"><legend>It was not allowed to run</legend>' +
    t.denied
      .map(
        (d) =>
          '<label class="check"><input type="checkbox" data-run="' +
          esc(d.run) +
          '"' +
          (d.usual ? ' checked' : '') +
          ' /><span>' +
          (toolNames[d.run] || '<code>' + esc(visible(d.run)) + ' …</code>') +
          '</span></label>',
      )
      .join('') +
    (vision
      ? '<label class="check everywhere"><input type="checkbox" data-everywhere checked /><span>Also for the other goals of “' +
        esc(vision.title) +
        '”</span></label>'
      : '') +
    actButton('permit', 'Allow and try again', 'primary') +
    '</fieldset>'
  );
}
const optionButtons = (options) =>
  options
    .map((o, i) =>
      actButton('answer', '<b>' + (i + 1) + '</b>' + esc(o), 'option', ' data-answer="' + esc(o) + '"'),
    )
    .join('');
/** Whether an answer also becomes a rule, which holds in `scope`. Both have to fit into it whole. */
function rememberBox(question, scope) {
  const long = new Blob([question]).size > 2000,
    label = 'Remember for all goals in ' + (scope.split('/').filter(Boolean).at(-1) || '/');
  return (
    '<label class="remember" title="' +
    esc(scope) +
    '"><input type="checkbox"' +
    (long ? ' disabled' : '') +
    ' /><span data-label="' +
    esc(label) +
    '">' +
    (long ? 'This question is too long to be remembered' : esc(label)) +
    '</span></label>'
  );
}
/** An answer that is typed may be too long for that. */
function limitRemember(input) {
  const box = input.closest('form').nextElementSibling?.querySelector('input'),
    text = box?.nextElementSibling;
  if (!box || (box.disabled && !text.dataset.long)) return;
  const long = [...input.value.trim()].length > 2000;
  box.disabled = long;
  if (long) {
    box.checked = false;
    text.dataset.long = 1;
  } else delete text.dataset.long;
  text.textContent = long ? 'An answer of more than 2,000 characters cannot be remembered' : text.dataset.label;
}
document.addEventListener('input', (e) => {
  if (e.target.matches('.answer input')) limitRemember(e.target);
});
const answerForm = (title, question, scope) =>
  '<form class="answer"><input aria-label="Answer for ' +
  esc(title) +
  '" placeholder="Or type an answer…" maxlength="8000" autocomplete="off" /><button>Send</button></form>' +
  rememberBox(question, scope);

/* Command: the inbox */

const MOST = 10000;
const PLUS =
  '<svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14"><path d="M7 2.5v9M2.5 7h9" /></svg>';
const FOLDER =
  '<svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14"><path d="M1.5 3.5h4l1.3 1.5h5.7v6.5h-11z" /></svg>';
const CROSS =
  '<svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14"><path d="M3.5 3.5l7 7M10.5 3.5l-7 7" /></svg>';
const CHEVRON =
  '<svg class="chevron" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10"><path d="M3.5 2l3 3-3 3"/></svg>';
let inbox = new Map();
const cardKey = (i) =>
  i.kind === 'approval'
    ? ['approval', i.session, i.version].join(':')
    : // The same for the same question or failure, whichever tasks it is about.
      [i.kind, i.goal, i.key].join(':');
/** The tasks that share a card, folded. */
const memberList = (i, label) =>
  i.count > 1
    ? '<details class="members"><summary>' +
      CHEVRON +
      label +
      '</summary><div>' +
      i.tasks.map((n) => '<a href="#/goal/' + esc(i.goal) + '/' + n + '">#' + n + '</a>').join('') +
      (i.count > i.tasks.length ? '<span>and ' + (i.count - i.tasks.length) + ' more</span>' : '') +
      '</div></details>'
    : '';
/** A link to what a goal assumed, if the human has not looked yet. */
function assumedLink(id, key = '') {
  // A goal that is opened by its link can come before the overview.
  const n = overview?.goals.find((g) => g.id === id)?.assumptions;
  return n
    ? '<a class="assumed" data-key="assumed' +
        key +
        '" href="#/goal/' +
        esc(id) +
        '/assumptions">' +
        plural(n, 'assumption') +
        ' to check</a>'
    : '';
}
/** What comes after the trial. */
const TRIED =
  actButton('continue', 'Continue', 'primary') +
  actButton('instruction', 'Change the instruction') +
  actButton('stop-each', 'Stop');
/** For a task that the human took over. */
const YOURS = actButton('accept', 'Use my work', 'primary') + actButton('give-back', 'Give it back to an agent');
const cards = {
  ask: (i) => ({
    pill: i.yours ? pill('s1', 'With you') : pill('s0', 'Question'),
    main: i.text,
    fold: memberList(i, 'Asked by ' + i.count + ' tasks'),
    more: i.waiting ? plural(i.waiting, 'task waits', 'tasks wait') + ' on this one' : '',
    change: i.yours ? YOURS : optionButtons(i.options) + answerForm(i.title, i.text, i.scope),
    last: i.count > 1 ? '' : continueButton(i.talk.split(':')[1]),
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
  tried: (i) => ({
    pill: pill('s1', 'First items tried'),
    main: i.text + '. Continue with the other ' + i.count + '?',
    list:
      '<ul class="ended trial">' +
      i.trial
        .map(
          (t) =>
            '<li><a href="#/goal/' +
            esc(i.goal) +
            '/' +
            t.n +
            '">#' +
            t.n +
            ' ' +
            esc(t.title) +
            '</a> <small>' +
            esc((t.state === 'done' ? '' : stateChips[t.state][1] + ': ') + t.text) +
            '</small></li>',
        )
        .join('') +
      '</ul>',
    more: i.tried > i.trial.length ? 'and ' + (i.tried - i.trial.length) + ' more' : '',
    change: TRIED,
  }),
  stuck: (i) => ({
    pill: pill('s4', 'No agent'),
    main: i.text,
    change: actButton('settings', 'Choose agents', 'primary') + actButton('done', 'Mark goal done'),
    visit: actButton('open', 'Open'),
  }),
  watch: (i) => ({
    pill: pill('s4', 'Aims not met'),
    main: i.rounds ? 'Not there after ' + plural(i.rounds, 'try', 'tries') : 'Agents need your help',
    more: i.text,
    change: actButton('look', 'Try again', 'primary'),
    visit: actButton('open', 'Open'),
    last: actButton('settings', 'Settings') + actButton('done', 'Mark goal done'),
  }),
  taste: (i) => ({
    pill: pill('s0', 'Your judgment'),
    main: 'All that can be verified is true. Is this?',
    list: aimsMarkup(i, i.asks.map((a) => a.aim), true),
    change: actButton('confirm', 'Yes, all of it', 'primary') + actButton('short', 'Not yet'),
    visit: i.changes ? actButton('diff', 'Show changes') : actButton('open', 'Open'),
  }),
  better: (i) => ({
    pill: pill('s1', 'Saved agent'),
    main: '“' + i.title + '” could work better',
    list:
      '<p class="soft">' +
      esc('Its tasks keep failing the first time. ' + i.text) +
      '</p><p class="rewrite">' +
      rewrite(i.was, i.how) +
      '</p>',
    change: actButton('use-draft', 'Use it', 'primary') + actButton('keep-agent', 'Keep as it is'),
    last: actButton('edit-draft', 'Edit first'),
  }),
  budget: (i) => ({
    pill: pill('s0', 'Task limit'),
    main: 'This goal reached its limit of ' + plural(i.budget, 'task') + (i.daily ? ' a day' : ''),
    more: plural(i.count, 'proposed task waits', 'proposed tasks wait') + ' for more room.',
    change: i.budget < MOST ? actButton('more-tasks', 'Allow 100 more', 'primary') : '',
    visit: actButton('open', 'Open'),
  }),
  failed: (i) =>
    i.count > 1
      ? {
          pill: pill('s4', 'Failed'),
          main: i.count + (i.unreviewed ? ' tasks could not be reviewed' : ' tasks failed the same way'),
          more: i.text,
          fold: memberList(i, 'Show the tasks'),
          change:
            (i.unreviewed ? actButton('accept', 'Accept all ' + i.count + ' without review') : '') +
            actButton('retry', 'Retry all ' + i.count),
          last: actButton('cancel', 'Cancel all ' + i.count),
        }
      : {
          pill: pill('s4', 'Failed'),
          main: i.unreviewed
            ? 'The work could not be reviewed'
            : i.attempts < 3
              ? 'The work could not be landed'
              : 'Gave up after 3 attempts',
          more: i.text,
          change:
            (i.unreviewed ? actButton('accept', 'Accept without review') : '') + actButton('retry', 'Retry'),
          visit: actButton('open-task', 'Open task'),
          last: continueButton(i.talk.split(':')[1]) + actButton('cancel', 'Cancel task'),
        },
  'finished-many': (i) => ({
    pill: pill('s2', 'Finished'),
    main: i.count + ' goals are finished',
    list:
      '<ul class="ended">' +
      i.goals
        .map(
          (g) =>
            '<li><a href="#/goal/' +
            esc(g.id) +
            '">' +
            esc(g.title) +
            '</a> <small>' +
            esc(g.text) +
            '</small> ' +
            assumedLink(g.id, g.id) +
            '</li>',
        )
        .join('') +
      '</ul>',
    more: i.count > i.goals.length ? 'and ' + (i.count - i.goals.length) + ' more' : '',
    change: actButton('finish', 'Mark all done', 'primary'),
  }),
  finished: (i) =>
    i.changes
      ? {
          pill: pill('s2', overview.goals.find((g) => g.id === i.goal)?.watch ? 'Ready to merge' : 'Goal finished'),
          main: changeText(i.changes),
          more: i.text,
          list: assumedLink(i.goal),
          change: i.base ? actButton('merge', 'Merge into ' + esc(i.base), 'primary') : '',
          visit: actButton('diff', 'Show changes'),
          last: actButton('done', 'Mark goal done') + actButton('open', 'Open'),
        }
      : {
          pill: pill('s2', 'Goal finished'),
          main: i.text,
          list: assumedLink(i.goal),
          change: actButton('done', 'Mark goal done', 'primary'),
          visit: actButton('open', 'Open'),
          last: actButton('add-task', 'Add a task'),
        },
  approval: (i) => ({
    pill: pill('s0', 'Approval'),
    main: 'Allow this once?',
    code: i.text,
    more: 'In ' + folderName(i.cwd),
    change: actButton('allow', 'Allow once', 'primary') + actButton('decline', 'Decline'),
    visit: actButton('session', 'Open session'),
  }),
};
/** What changes from one text to another, sentence by sentence. */
function rewrite(was, now) {
  const parts = (text) => text.match(/\n|[^.!?\n]+(?:[.!?]+|(?=\n)|$)[ ]*|[.!?]+[ ]*/g) || [];
  const a = parts(was),
    b = parts(now),
    put = (tag, all) => (all.length ? '<' + tag + '>' + esc(all.join('')) + '</' + tag + '>' : '');
  if (a.length * b.length > 1e6) return put('del', a) + '\n' + put('ins', b);
  const same = (i, j) => a[i].trim() === b[j].trim();
  // The length of what both have in common from here on.
  const left = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      left[i][j] = same(i, j) ? left[i + 1][j + 1] + 1 : Math.max(left[i + 1][j], left[i][j + 1]);
  let out = '',
    gone = [],
    come = [];
  const flush = () => {
    out += put('del', gone) + put('ins', come);
    gone = [];
    come = [];
  };
  for (let i = 0, j = 0; i < a.length || j < b.length; ) {
    if (i < a.length && j < b.length && same(i, j)) {
      flush();
      out += esc(b[j]);
      i++;
      j++;
    } else if (j >= b.length || (i < a.length && left[i + 1][j] >= left[i][j + 1])) gone.push(a[i++]);
    else come.push(b[j++]);
  }
  flush();
  return out;
}
function cardMarkup(i) {
  const c = cards[i.kind](i);
  const actions = canChange() ? (i.denied ? blocked(i, i.goal) : '') + c.change + (c.visit || '') + (c.last || '') : (c.visit || '') + (c.last || '');
  return (
    '<article class="card" tabindex="-1"><h3><button class="cardTitle" data-key="title"><span>' +
    inline(c.main, esc, false) +
    '</span>' +
    CHEVRON +
    '</button></h3><div class="cardHead">' +
    c.pill +
    '<span class="where">' +
    (c.where
      ? '<span>' + esc(c.where) + '</span>'
      : i.goal
        ? '<a href="#/goal/' + esc(i.goal) + (i.task && i.count === 1 ? '/' + i.task : '') + '">' + esc(i.goalTitle) + '</a>'
        : i.session || i.draft
          ? '<span>' + esc(i.title) + '</span>'
          : '') +
    (i.task && i.count === 1 ? '<span class="taskName">' + esc(i.title) + '</span>' : '') +
    '</span></div><div class="cardBody">' +
    (c.code ? '<code>' + esc(c.code) + '</code>' : '') +
    (c.list || '') +
    (c.more ? '<div class="soft text">' + rich(c.more) + '</div>' : '') +
    (c.fold || '') +
    (actions ? '<div class="acts">' + actions + '</div>' : '') +
    '</div></article>'
  );
}
// One card is open at a time. The next one takes its place when it is gone.
let openCard = '',
  openAt = 0;
function showCard(key = openCard) {
  const all = [...$('inbox').children],
    found = all.findIndex((el) => el.dataset.key === key);
  openAt = found >= 0 ? found : Math.max(0, Math.min(openAt, all.length - 1));
  openCard = all[openAt]?.dataset.key || '';
  for (const el of all) {
    const on = el.dataset.key === openCard;
    el.classList.toggle('open', on);
    el.querySelector('.cardTitle').setAttribute('aria-expanded', on);
  }
}
$('inbox').addEventListener('click', (e) => {
  if (e.target.closest('.cardTitle')) showCard(e.target.closest('.card').dataset.key);
});
function renderInbox() {
  const box = $('inbox'),
    at = [...box.children].findIndex((el) => el.contains(document.activeElement));
  inbox = new Map(overview.inbox.map((i) => [cardKey(i), i]));
  sync(
    box,
    [...inbox].map(([key, i]) => [key, cardMarkup(i)]),
  );
  showCard();
  // The focused card is gone. Continue with the one that took its place.
  if (at >= 0 && !box.contains(document.activeElement))
    (box.children[Math.min(at, box.children.length - 1)] || $('command')).focus({
      preventScroll: true,
    });
  const total = overview.inboxTotal;
  $('needsJump').hidden = !total;
  paint($('needsJump'), '<span>' + total + (total === 1 ? ' needs you' : ' need you') + '</span>' + CHEVRON);
  const     busy = overview.goals.filter((g) => g.counts.running).length;
  $('needsCount').textContent = total || '';
  $('inbox').hidden = !total;
  $('keys').hidden = !canChange();
  paint(
    $('inboxNote'),
    total > inbox.size
      ? '<p class="soft">Showing the first ' + inbox.size + ' of ' + total + '.</p>'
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

/* Notifications: one for the cards that arrived while the human looked elsewhere */

const SOON = 10000;
const loaded = Date.now();
let ringing = localStorage.tyrantNotify === 'on',
  fresh = new Set(),
  ring = 0,
  // What the last overview showed. A finished goal is not news when it moves to a shared card.
  noted = null;
const allowed = () => window.Notification?.permission;
const watching = () => ringing && allowed() === 'granted';
const looking = () => !document.hidden && document.hasFocus();
// Nobody would see an update.
const resting = () => document.hidden && !watching();
function renderBell() {
  const why = {
    undefined: 'This browser has no notifications',
    denied: 'Notifications are blocked for this page. Allow them in the settings of your browser.',
  }[allowed()];
  $('bell').setAttribute('aria-pressed', watching());
  $('bellState').textContent = watching() ? 'On' : 'Off';
  $('bell').title = why || (watching() ? 'Notifications are on' : 'Notify me when something needs a decision');
  return why;
}
$('bell').onclick = async () => {
  ringing = !watching();
  if (ringing && allowed() === 'default') await Notification.requestPermission();
  const why = renderBell();
  if (ringing && why) toast(why);
  ringing = watching();
  localStorage.tyrantNotify = ringing ? 'on' : 'off';
};
renderBell();
function noteCards() {
  const known = noted;
  noted = new Set(
    overview.inbox.flatMap((i) => [cardKey(i), ...(i.ids || []).map((id) => cardKey({ kind: 'finished', goal: id }))]),
  );
  if (!known) return;
  // What only moved up in a long list was there before. Approvals are always at its top.
  for (const i of overview.inbox)
    if (!known.has(cardKey(i)) && (i.session || i.at >= loaded)) fresh.add(cardKey(i));
  if (looking() || !watching()) fresh.clear();
  if (fresh.size && !ring) ring = setTimeout(tell, SOON);
}
function tell() {
  ring = 0;
  const news = looking() ? [] : overview.inbox.filter((i) => fresh.has(cardKey(i)));
  fresh.clear();
  if (!news.length || !watching()) return;
  const [i] = news,
    { main, code } = cards[i.kind](i),
    text = news.length > 1 ? plural(news.length, 'new decision') : code || main;
  const n = new Notification(text.length > 120 ? text.slice(0, 119) + '…' : text, {
    body: news.length > 1 ? '' : i.kind === 'goal' ? 'Suggested goal' : i.goalTitle || (i.session ? i.title : ''),
    icon: '/logo.svg',
    tag: 'tyrant',
  });
  n.onclick = () => {
    window.focus();
    go('#/command');
    n.close();
  };
}
listen($('inbox'), (b) => {
  const el = b.closest('.card'),
    i = inbox.get(el.dataset.key);
  return [el, { ...i, session: i.session || i.talk, n: i.task, rest: i.count, cwd: i.cwd || overview.goals.find((g) => g.id === i.goal)?.cwd }];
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
/** The limits of an account as they are now: what is used up, and when that ends. */
function limitsOf(a) {
  // A window that ended is full again.
  const windows = a.windows.map((w) => (w.reset * 1000 > Date.now() ? w : { ...w, left: 100, reset: 0 })),
    spent = windows.filter((w) => w.reset && w.left != null && w.left <= overview.reserve);
  return {
    windows,
    back: Math.max(a.hold, ...spent.map((w) => w.reset * 1000)),
    out: a.hold || spent.some((w) => w.left < 1),
  };
}
const accountKey = (a) => [a.machine, a.agent, a.profile].join(':');
function accountMarkup(a) {
  const reserve = overview.reserve,
    { windows, back, out } = limitsOf(a),
    left = (w) => (w.left == null ? 'Unknown' : Math.round(w.left) + '% left');
  const least = windows.filter((w) => w.left != null).sort((x, y) => x.left - y.left)[0];
  const state = a.absent
    ? '<span class="pill s4">' + esc(a.reason) + '</span><small>next try in ' + ahead(back) + '</small>'
    : out
      ? '<span class="pill s4" title="' +
        esc(a.reason) +
        '"><span class="wide">Limit reached ·&nbsp;</span>back in ' +
        ahead(back) +
        '</span>'
      : a.usable
        ? ''
        : pill('s0', 'Saving the last ' + reserve + '% for you');
  return (
    '<article class="account' +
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
/** A time in the next days: "22:40", or "Fri 09:15". */
function clock(t) {
  const at = new Date(t),
    two = (n) => String(n).padStart(2, '0'),
    time = two(at.getHours()) + ':' + two(at.getMinutes());
  if (at.toDateString() === new Date().toDateString()) return time;
  const days = (t - Date.now()) / 86400000;
  return (
    at.toLocaleDateString('en', days < 6 ? { weekday: 'short' } : { day: 'numeric', month: 'short' }) + ' ' + time
  );
}
/** Why agents cannot work somewhere, unless the human wanted it so. The reserve is wanted. */
const troubles = ({ machines, accounts }) => [
  ...machines
    .filter((m) => ['offline', 'error'].includes(m.state))
    .map((m) => (m.state === 'offline' ? m.name + ' offline' : m.name + ': ' + m.text)),
  ...accounts
    .filter((a) => limitsOf(a).out)
    .map((a) =>
      a.absent
        ? a.reason + (a.machine ? ' on ' + a.machine : '')
        : runnerName(a) + ' at its limit until ' + clock(limitsOf(a).back),
    ),
];
$('connection').onclick = $('openHosts').onclick = () => {
  $('hostsDialog').showModal();
  renderAccounts();
};
function renderAccounts() {
  if (!overview) return;
  const { machines, accounts } = overview;
  $('addMachine').hidden = !canChange();
  $('hostsText').textContent = [
    machines.length ? plural(machines.length + 1, 'machine') : 'This computer',
    accounts.length && plural(accounts.length, 'account'),
    overview.running + ' of ' + overview.capacity + ' agents running',
  ]
    .filter(Boolean)
    .join(' · ');
  paint(
    $('hostsTrouble'),
    [...troubles(overview), ...(settings.warnings || [])].map((text) => '<p class="pill s4">' + esc(text) + '</p>').join(''),
  );
  if (!$('hostsDialog').open) return;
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
  g.waitingWhy
    ? pill('s3', 'Waiting: ' + g.waitingWhy)
    : g.waitingUntil
      ? pill('s3', 'Waiting for limits · ' + ahead(g.waitingUntil))
      : g.stuck
        ? pill('s4', 'No agent: ' + g.stuck)
        : g.waitingFor
          ? pill('s3', 'Waiting for ' + g.waitingFor)
          : '';
/* What the last test of its aims found. */
const watchStates = {
  holds: ['s2', 'All aims met'],
  doubt: ['s0', 'Testing again'],
  fails: ['s3', 'Not there yet'],
  merge: ['s0', 'Ready to merge'],
  ask: ['s0', 'Your judgment'],
  stuck: ['s4', 'Needs you'],
};
const watchPill = ({ watch: w }) =>
  watchStates[w.state] ? pill(...watchStates[w.state]) : w.minutes ? pill('s3', 'Kept alive') : '';
const span = (minutes) => {
  const [n, unit] =
    minutes % 1440 === 0 ? [minutes / 1440, 'day'] : minutes % 60 === 0 ? [minutes / 60, 'hour'] : [minutes, 'minute'];
  return n === 1 ? unit : plural(n, unit);
};
function watchText(g) {
  const w = g.watch,
    busy = g.counts.todo + g.counts.running + g.counts.checking;
  return [
    w.minutes && (w.aims.length ? 'Tested every ' : 'An agent does it every ') + span(w.minutes),
    w.at && (w.minutes ? 'last ' : 'tested ') + ago(w.at),
    g.state !== 'active' || !w.minutes
      ? ''
      : busy
        ? 'next once the work is over'
        : w.state === 'merge'
          ? 'next once you merged'
          : w.next > Date.now() && 'next in ' + ahead(w.next),
  ]
    .filter(Boolean)
    .join(' · ');
}
const metText = (g) => {
  const all = aimsOf(g).length,
    met = g.watch?.met ?? g.watch?.results.filter((r) => r.met).length;
  return all ? met + ' of ' + plural(all, 'aim') + ' met' : '';
};
const live = (g) => g.total - g.counts.cancelled;
/** Nothing of it is done by tasks, so their number says nothing. */
const quiet = (g) => !g.vision || (g.watch?.minutes && !live(g));
/** The goals of a vision that were not only suggested, and those that were. */
const goalsOf = (vision) => overview.goals.filter((g) => g.vision === vision && g.state !== 'suggested');
const suggestedFor = (vision) => overview.suggested.filter((i) => i.vision === vision);
function bar(g) {
  const c = g.counts,
    all = live(g);
  const parts = {
    done: c.done,
    busy: c.running + c.checking,
    // What waits for the first items does not wait for the human.
    wait: c.asking + c.proposed - (g.trying ? g.rest : 0),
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
  if (g.state === 'suggested') return pill('s1', 'Suggested');
  if (c.asking) return pill('s0', plural(c.asking, 'question'));
  if (c.proposed > g.held + g.rest) return pill('s0', 'Plan ready');
  if (g.rest && !g.trying) return pill('s0', 'First items tried');
  if (g.held) return pill('s0', 'Task limit');
  if (c.failed) return pill('s0', c.failed + ' failed');
  if (g.watch && !g.merged) return watchPill(g);
  if (g.merged) return g.finished ? pill('s2', 'Merged') : '';
  return g.finished ? pill('s0', 'Finished') : '';
}
const sharePill = (g) => (g.shared ? pill('s3', 'Shared with ' + g.shared) : '');
/** The one thing to know about a goal in a list: what it waits for, or how far it is. */
function standing(g) {
  const c = g.counts,
    all = aimsOf(g).length,
    met = g.watch?.met ?? 0;
  const news = (g.state === 'active' && waitPill(g)) || (g.watch?.state === 'fails' && g.state === 'active' && !c.asking && !c.failed && !c.proposed ? '' : goalPill(g));
  if (news) return news;
  if (quiet(g)) return '<span class="count">' + (all ? met + ' of ' + plural(all, 'aim') + ' met' : g.vision ? 'Kept alive' : '') + '</span>';
  return live(g) ? '<span class="count">' + c.done + ' of ' + live(g) + '<span class="sr"> tasks done</span></span>' : '<span class="count">No tasks yet</span>';
}
function goalMarkup(g) {
  const busy = g.counts.running + g.counts.checking;
  return (
    '<a class="goalRow" href="#/goal/' +
    esc(g.id) +
    '"><strong><span>' +
    esc(g.title) +
    '</span>' +
    (busy ? '<i class="dot s1" role="img" aria-label="' + busy + ' running" title="' + busy + ' running"></i>' : '') +
    '</strong>' +
    (quiet(g) || !live(g) || g.finished || g.state === 'done' ? '' : bar(g)) +
    standing(g) +
    '</a>'
  );
}
const steps = (g) =>
  '<span class="steps" aria-hidden="true">' +
  Array.from({ length: Math.min(aimsOf(g).length, 8) }, (_, i) => '<i' + (i < (g.watch?.met ?? 0) ? ' class="met"' : '') + '></i>').join('') +
  '</span>';
// What the human unfolded: suggestions by their goal, and the lists of visions by their ID.
const looked = new Set(),
  allOf = new Set();
/** A goal that an agent suggested, in its vision: why, and all it would do once it is unfolded. */
function suggestionMarkup(i) {
  const open = looked.has(i.goal),
    [about, details] = parts(i.text),
    key = (name) => '" data-key="' + name + ':' + esc(i.goal) + '"';
  return (
    '<div class="suggestion" data-goal="' +
    esc(i.goal) +
    '"><div><button class="what' +
    key('what') +
    ' data-look="' +
    esc(i.goal) +
    '" aria-expanded="' +
    open +
    '"><span>' +
    esc(i.goalTitle) +
    '</span><small>' +
    esc(plain(i.why || parts(i.text)[0] || (i.by && 'From ' + i.by))) +
    '</small></button>' +
    (canChange()
      ? '<button class="start' + key('start') + ' data-do="active">Start</button><button class="bare drop' + key('drop') + ' data-do="discard" aria-label="Discard ' + esc(i.goalTitle) + '" title="Discard">' + CROSS + '</button>'
      : '') +
    '</div>' +
    (open
      ? '<div class="more">' +
        (about ? '<div class="text">' + rich(about) + '</div>' : '') +
        (aimsOf(i).length ? '<div><h4>Done when</h4>' + aimsMarkup(i) + '</div>' : '') +
        (runsOf(i).length ? runsMarkup(i) : '') +
        (details ? '<details><summary>' + CHEVRON + 'Details for the agents</summary><div class="text">' + rich(details) + '</div></details>' : '') +
        '<p class="soft">' +
        esc(
          [
            'In ' + folderName(i.cwd),
            joined([...new Set(i.runners.map(runnerName))]),
            [i.count > i.plan && plural(i.count - i.plan, 'task'), i.plan && (i.count > i.plan ? 'a' : 'A') + 'n agent plans the work']
              .filter(Boolean)
              .join(' and '),
            reach(i, 'wants to edit files'),
            i.by && 'from ' + i.by,
            i.trustAsked && 'asked to use the project’s own Claude settings, which is off',
          ]
            .filter(Boolean)
            .join(' · '),
        ) +
        '</p><a href="#/goal/' +
        esc(i.goal) +
        '">Open this goal</a></div>'
      : '') +
    '</div>'
  );
}
// More open goals than this get a filter, and a vision shows only so many of its own at first.
const MANY = 12,
  SHOWN = 8;
function visionMarkup(v, goals, ideas, all) {
  const busy = v.counts.running + v.counts.checking,
    done = goalsOf(v.id).filter((g) => g.state === 'done').length,
    shown = all ? goals : goals.slice(0, SHOWN),
    status = standing(v);
  return (
    '<section class="vision" aria-label="' +
    esc(v.title) +
    '"><h2><a href="#/goal/' +
    esc(v.id) +
    '">' +
    esc(v.title) +
    '</a>' +
    (busy ? '<i class="dot s1" role="img" aria-label="' + busy + ' running" title="Agents test its aims or look for goals"></i>' : '') +
    steps(v) +
    status +
    '</h2>' +
    shown.map(goalMarkup).join('') +
    (shown.length < goals.length
      ? '<button class="bare" data-all="' + esc(v.id) + '" data-key="all">Show all ' + goals.length + '</button>'
      : '') +
    (ideas.length ? '<h3>Suggested by agents</h3>' + ideas.map(suggestionMarkup).join('') : '') +
    '<div class="foot">' +
    (canChange() && v.state !== 'done' ? '<button class="bare add" data-add="' + esc(v.id) + '" data-key="add">' + PLUS + 'Add a goal</button>' : '') +
    (done ? '<a href="#/goal/' + esc(v.id) + '">' + done + ' done</a>' : '') +
    '</div></section>'
  );
}
function renderVisions() {
  const visions = overview.goals.filter((g) => !g.vision),
    wanted = $('goalFilter').value.trim().toLowerCase(),
    fits = (g) => [g.title || g.goalTitle, ...(g.labels || [])].some((text) => text.toLowerCase().includes(wanted));
  let count = 0,
    found = 0;
  const open = [],
    over = [];
  for (const v of visions) {
    const goals = goalsOf(v.id).filter((g) => g.state !== 'done'),
      ideas = suggestedFor(v.id);
    if (v.state === 'done' && !goals.length) {
      over.push(v);
      continue;
    }
    count += goals.length;
    // A vision that fits keeps all of its goals.
    const all = !wanted || fits(v),
      some = all ? goals : goals.filter(fits),
      hints = all ? ideas : ideas.filter(fits);
    if (!all && !some.length && !hints.length) continue;
    found += some.length;
    open.push([v.id, visionMarkup(v, some, hints, !!wanted || allOf.has(v.id))]);
  }
  $('goalFind').hidden = count <= MANY && !wanted;
  $('goalShown').textContent = wanted ? found + ' of ' + plural(count, 'goal') : '';
  sync($('goalRows'), open);
  const first = !visions.length;
  $('noGoals').hidden = !first;
  $('firstSteps').hidden = !canChange();
  $('addVision').hidden = first || !canChange();
  $('doneToggle').hidden = !over.length;
  paint($('doneToggle'), CHEVRON + plural(over.length, 'vision') + ' reached');
  const show = $('doneToggle').getAttribute('aria-expanded') === 'true';
  $('doneRows').hidden = !show || !over.length;
  sync($('doneRows'), show ? over.map((v) => [v.id, goalMarkup(v)]) : []);
}
// The lists of goals, on the first page and on the one of a vision.
for (const box of [$('goalRows'), $('leading')]) {
  box.addEventListener('click', (e) => {
    const b = e.target.closest('[data-look], [data-all], [data-add]');
    if (!b) return;
    const { look, all, add } = b.dataset;
    if (add) return openGoalDialog(null, null, add);
    if (look) looked.has(look) ? looked.delete(look) : looked.add(look);
    if (all) allOf.add(all);
    box === $('goalRows') ? renderVisions() : renderLeading();
  });
  listen(box, (b) => {
    const el = b.closest('.suggestion');
    if (!el) return [$('leading'), goalTarget()];
    return [el, { ...overview.suggested.find((i) => i.goal === el.dataset.goal), suggested: true }];
  });
}
$('goalFilter').oninput = renderVisions;
$('doneToggle').onclick = () => {
  $('doneToggle').setAttribute('aria-expanded', $('doneToggle').getAttribute('aria-expanded') !== 'true');
  renderVisions();
};
$('needsJump').onclick = () => {
  $('needs').scrollIntoView();
  $('inbox').firstElementChild?.focus({ preventScroll: true });
};
function renderCommand() {
  if (!overview || pressing()) return;
  $('trouble').textContent = overview.trouble;
  renderInbox();
  renderVisions();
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
    const next = all[card ? Math.max(0, Math.min(all.indexOf(card) + step, all.length - 1)) : openAt];
    showCard(next.dataset.key);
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

const LIMIT = 20,
  // More tasks than this are shown one group at a time.
  FEW = 20;
let board = null,
  sought = 0,
  openTask = 0,
  reveal = 0,
  full = null,
  fetching = '',
  // What is shown below the goal: its tasks, or one of `sides`. In a long goal, one group of tasks.
  side = 'tasks',
  picked = '',
  workOpen = false,
  briefOpen = false,
  runsOpen = false,
  goalAsked = 0,
  goalShown = 0;
const unfolded = new Set(),
  // Where the page of a long group starts, by group.
  pages = new Map();
const wantedTasks = () => $('taskFilter').value.trim();
function showGoal() {
  board = full = null;
  openTask = reveal = sought = 0;
  fetching = '';
  side = 'tasks';
  picked = '';
  workOpen = briefOpen = runsOpen = false;
  unfolded.clear();
  pages.clear();
  $('taskFilter').value = '';
  $('taskGroups').replaceChildren();
  $('goalBody').hidden = $('goalGone').hidden = true;
  $('goalView').scrollTop = 0;
}
async function loadGoal() {
  const id = goalId,
    serial = ++goalAsked;
  try {
    const v = await readGoal(id, wantedTasks(), wantedTasks() ? 0 : openTask, pages);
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
/** A goal with the first tasks of each group, or those from another page. */
async function readGoal(id, filter = '', n = 0, from = new Map()) {
  const v = await api('goal', { id, filter, n });
  for (const [name, offset] of from) {
    const [, , states] = groups.find(([id]) => id === name);
    if (offset >= countOf(v.found, states)) {
      from.delete(name);
      continue;
    }
    const { tasks } = await api('goal', { id, filter, state: states[0], offset });
    const others = v.tasks.filter((t) => !states.includes(t.state) || t.n === n);
    v.tasks = [...new Map([...others, ...tasks].map((t) => [t.n, t])).values()];
  }
  return v;
}
const countOf = (found, states) => states.reduce((n, s) => n + found[s], 0);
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
/** One of the items that wait until the first ones were tried. */
const isRest = (t) => t.state === 'proposed' && t.origin === 'each';
function secondLine(t) {
  switch (t.state) {
    case 'asking':
      return t.question;
    case 'failed':
      return t.feedback;
    case 'running': {
      const { machine } = t.runner,
        quietly = t.quiet ? 'No output for ' + t.quiet + 'm' : '';
      if (lostAt(t))
        return 'Lost contact with ' + machine + ' ' + ago(lostAt(t)) + '. The agent keeps working there.';
      return [machine && 'Running on ' + machine, quietly].filter(Boolean).join(' · ');
    }
    case 'checking':
      return t.landing ? 'Joining the work of the other tasks' : 'Being reviewed';
    case 'todo':
      return t.ready
        ? ''
        : 'Waits on ' + t.waits.map((n) => '#' + n).join(', ');
    case 'done':
      return t.result;
    case 'proposed':
      // The title says all that is special about an item.
      return !isRest(t) ? t.brief : board.goal.trying ? 'Waits until the first items were tried' : '';
  }
  return '';
}
const kinds = { plan: 'Plan', review: 'Review', improve: 'Improve', judge: 'Test', discover: 'Discover' };
/** Who does a task, and since when. */
function taskMeta(t) {
  const { runners } = board.goal;
  return [
    kinds[t.kind],
    t.who,
    // A goal uses one account of a provider, so its name says enough here.
    t.runner && (runners.length > 1 || t.runner.machine) && t.runner.agent + (t.runner.machine ? ' on ' + t.runner.machine : ''),
    ['running', 'checking', 'done'].includes(t.state) && (age(t.updated) === 'now' ? 'just now' : age(t.updated)),
  ]
    .filter(Boolean)
    .map((text, i, all) => '<span' + (i < all.length - 1 ? ' class="who"' : '') + '>' + esc(text) + '</span>')
    .join('');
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
    (lead ? '<p>' + esc(lead) + '</p><pre class="output">' + esc(output || 'No output') + '</pre>' : rich(text)) +
    '</div></div>'
  );
}
function taskBody(t) {
  if (full?.n !== t.n) return '<div class="taskBody"><p class="soft">Loading…</p></div>';
  const field = (name, text) =>
    text
      ? '<div><h4 class="cap">' + name + '</h4><div class="text">' + rich(text) + '</div></div>'
      : '';
  const acts = !canChange()
    ? ''
    : (['asking', 'failed'].includes(t.state) ? blocked(t, goalId) : '') +
      (t.yours ? YOURS : t.state === 'asking' ? optionButtons(t.options) + answerForm(t.title, t.question, board.goal.scope) : '') +
      (offers[t.state] || [])
        .filter((v) => !t.yours || v !== 'accept')
        .map((v) =>
          actButton(
            v,
            v === 'accept' && (t.state === 'checking' || t.unreviewed)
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
    (full.session ? actButton('transcript', 'Open transcript') : '') +
    (t.state === 'running' && inTerminal(t) ? actButton('terminal', 'Watch in terminal') : '') +
    (t.runner?.machine || !(full.session || t.state === 'running') ? '' : continueButton(t.runner?.agent, t.state === 'running'));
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
function taskMarkup(t) {
  const open = t.n === openTask,
    // The open task shows these texts in full below.
    line = open && !['running', 'checking', 'todo'].includes(t.state) ? '' : secondLine(t);
  return (
    '<li class="task" tabindex="-1"><button class="taskHead" data-open="' +
    t.n +
    '" aria-expanded="' +
    open +
    '"><span class="dot ' +
    (isRest(t) ? 's3' : stateChips[t.state][0]) +
    '" role="img" aria-label="' +
    stateChips[t.state][1] +
    '"></span><span class="taskText"><strong>' +
    // An instruction may name the item only further down.
    esc(t.title + (t.item && !t.title.includes(t.item) ? ' · ' + t.item : '')) +
    '</strong>' +
    (line ? '<span class="line' + (t.state === 'asking' ? ' ask' : lostAt(t) ? ' whole' : '') + '">' + esc(plain(line)) + '</span>' : '') +
    '</span><span class="taskMeta">' +
    taskMeta(t) +
    '<span class="num">#' +
    t.n +
    '</span></span></button>' +
    (open
      ? taskBody(t)
      : t.state === 'asking' && t.options.length && canChange()
        ? '<div class="taskBody"><div class="acts">' + blocked(t, goalId) + optionButtons(t.options) + rememberBox(t.question, board.goal.scope) + (t.runner?.machine ? '' : continueButton(t.runner?.agent)) + '</div></div>'
        : '') +
    '</li>'
  );
}
function renderGroups() {
  const { goal: g, found } = board,
    wanted = !!wantedTasks();
  $('taskFind').hidden = g.total <= 30 && !wanted;
  $('taskShown').textContent = wanted ? countOf(found, Object.keys(found)) + ' of ' + g.total : '';
  const planned = g.counts.proposed - g.rest;
  const all = groups
    .map(([id, name, states, order]) => ({
      id,
      name: id === 'proposed' && !planned ? 'The other items' : name,
      total: countOf(found, states),
      tasks: board.tasks.filter((t) => states.includes(t.state)).sort(order),
    }))
    .filter((g) => g.tasks.length);
  const many = g.total > FEW && all.length > 1;
  if (!all.some((one) => one.id === picked)) picked = all[0]?.id || '';
  const filled = many ? all.filter((one) => one.id === picked) : all;
  $('taskGroups').classList.toggle('many', many);
  const tab = (id, name, count, on) =>
    '<button role="tab" data-key="' +
    id +
    '" data-group="' +
    id +
    '" aria-controls="tasks" aria-selected="' +
    on +
    '" tabindex="' +
    (on ? 0 : -1) +
    '">' +
    name +
    ' <small>' +
    count +
    '</small></button>';
  const here = side === 'tasks';
  paint(
    $('groupTabs'),
    many
      ? all.map((one) => tab(one.id, one.name, one.total, here && one.id === picked)).join('')
      : tab('tasks', 'Tasks', g.total, here),
  );
  $('noTasks').hidden = all.length > 0;
  sync(
    $('taskGroups'),
    filled.map(({ id, name }) => [
      id,
      '<section class="taskGroup" aria-label="' +
        name +
        '"><div class="groupHead"></div><ul></ul><div class="pager"></div></section>',
    ]),
  );
  for (const { id, name, total, tasks } of filled) {
    const [head, list, pager] = $('taskGroups').querySelector('[data-key="' + id + '"]').children;
    const limit =
      id === 'cancelled' && !wanted && !unfolded.has('cancelled:open')
        ? 0
        : unfolded.has(id)
          ? PAGE
          : id === 'done'
            ? 10
            : LIMIT;
    const rows = tasks.slice(0, limit);
    // The open task stays visible wherever it is.
    const opened = tasks.find((t) => t.n === openTask);
    if (opened && !rows.includes(opened)) rows.push(opened);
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
        '<h2>' +
          name +
          '</h2><span class="count">' +
          total +
          '</span><span class="groupActs">' +
          (id === 'proposed' && canChange()
            ? (planned
                ? actButton('reject-plan', 'Reject all') + actButton('approve-plan', 'Approve all', 'primary')
                : '') + (g.rest && !g.trying ? TRIED : '')
            : '') +
          (id === 'cancelled' && !wanted ? fold('cancelled:open', limit ? 'Hide' : 'Show', !!limit) : '') +
          '</span>',
      );
    sync(
      list,
      rows.map((t) => [String(t.n), taskMarkup(t)]),
    );
    const from = pages.get(id) || 0,
      turn = (label, to, on) =>
        '<button data-key="' + label + '" data-page="' + id + ':' + to + '"' + (on ? '' : ' disabled') + '>' + label + '</button>';
    paint(
      pager,
      limit === PAGE && total > PAGE
        ? '<span>' +
            (from + 1) +
            '–' +
            Math.min(from + PAGE, total) +
            ' of ' +
            total +
            '</span>' +
            turn('Previous', from - PAGE, from > 0) +
            turn('Next', from + PAGE, from + PAGE < total)
        : limit && !unfolded.has(id) && total > limit
          ? fold(id, 'Show all ' + total)
          : '',
    );
  }
}
function renderHead() {
  const g = board.goal,
    c = g.counts;
  if ($('goalHead').dataset.busy) return;
  const state = { paused: ['s3', 'Paused'], done: ['s3', 'Done'], suggested: ['s1', 'Suggested'] }[g.state];
  const suggested = g.state === 'suggested',
    vision = !g.vision,
    may = canChange();
  const { changes: changed } = board,
    open = changed?.files && !changed.merged && g.base && may,
    ready = open && g.finished;
  const setup = [
    ['Agents', joined([...new Set(g.runners.map(runnerName))]) + ', at most ' + g.maxAgents + ' at once'],
    ['Folder', folderName(g.cwd)],
    !vision && ['Files', reach(g, 'edits allowed') + (g.isolate ? ', each task in its own copy' : '')],
    g.review && ['Review', vision ? 'every task of its goals' : 'every task'],
    g.trust && ['Settings', 'uses the project’s own Claude settings'],
    g.mode !== 'ask' && [
      'While away',
      { start: 'starts work by itself', decide: 'decides by itself' }[g.mode] +
        ', at most ' +
        plural(g.budget, 'task') +
        (g.watch?.minutes ? ' a day' : ''),
    ],
    g.labels?.length && ['Labels', g.labels.join(', ')],
    g.by && ['Suggested by', g.by],
  ].filter(Boolean);
  const merge = open ? actButton('merge', 'Merge into ' + esc(g.base), ready ? 'primary' : '') : '',
    add = vision ? '' : actButton('add-task', 'Add task'),
    look = g.watch && !vision && g.state === 'active' ? actButton('look', g.watch.aims.length ? 'Test now' : 'Do it now') : '';
  // One or two buttons that fit the moment. The others are in the menu.
  const front = !may
      ? ''
      : suggested
        ? actButton('active', 'Start', 'primary') + actButton('discard', 'Discard')
        : ready
          ? merge
          : g.state === 'paused'
            ? actButton('active', 'Resume', 'primary')
            : g.state === 'done'
              ? ''
              : add,
    rest = !may
      ? ''
      : (ready ? '' : merge) +
        (front === add ? '' : add) +
        look +
        (g.state === 'active' ? actButton('paused', 'Pause') : '') +
        (suggested ? '' : g.state === 'done' ? actButton('active', 'Reopen') : actButton('done', 'Mark done')) +
        actButton('settings', 'Settings') +
        actButton('duplicate', 'Duplicate') +
        (suggested ? '' : actButton('share', 'Share'));
  const judging = g.watch?.state === 'ask' && may;
  paint(
    $('goalHead'),
    '<div class="goalTop"><nav class="crumb" aria-label="Breadcrumb"><a href="#/command" data-key="crumb">Visions</a>' +
      (g.vision
        ? ' <i aria-hidden="true">/</i> <a href="#/goal/' +
          esc(g.vision) +
          '" data-key="vision">' +
          esc(overview?.goals.find((v) => v.id === g.vision)?.title || 'Vision') +
          '</a>'
        : '') +
      '</nav><div class="goalTitle"><h1>' +
      esc(g.title) +
      '</h1><div class="goalActs">' +
      front +
      menu('More actions', rest) +
      '</div></div>' +
      (quiet(g) || suggested || !live(g) ? '' : bar(g)) +
      '<div class="stats">' +
      (quiet(g) || !live(g) ? '' : '<b>' + c.done + ' of ' + live(g) + ' done</b>') +
      (vision ? '<b>Vision</b>' + (metText(g) && '<span>' + esc(metText(g)) + '</span>') : '') +
      (may ? '<button class="quiet where" data-do="folder" data-key="folder" title="' + esc(g.cwd) + '" aria-label="Folder ' + esc(folderName(g.cwd)) + '. Change">' + FOLDER + esc(folderName(g.cwd)) + '</button>' : '<span>in ' + esc(folderName(g.cwd)) + '</span>') +
      (state ? pill(...state) : '') +
      (g.watch && !changed?.merged && g.state === 'active' ? watchPill(g) : '') +
      waitPill(g) +
      (changed?.merged ? pill('s2', 'Merged') : '') +
      (c.running ? '<span>' + c.running + ' running</span>' : '') +
      (changed?.files ? actButton('diff', changeText(changed), 'quiet') : '') +
      assumedLink(g.id) +
      (g.watch && watchText(g) ? '<span>' + esc(watchText(g)) + '</span>' : '') +
      (g.doneHour ? '<span>' + g.doneHour + ' in the last hour</span>' : '') +
      sharePill(g) +
      // A suggestion shows all of it at once.
      (suggested
        ? ''
        : '<button class="quiet" id="runsToggle" data-key="runs" aria-expanded="' + runsOpen + '">Setup</button>') +
      '</div>' +
      (suggested || runsOpen
        ? '<div class="setup"><dl>' +
          setup.map(([name, text]) => '<dt>' + name + '</dt><dd>' + esc(text) + '</dd>').join('') +
          '</dl>' +
          (runsOf(g).length ? runsMarkup(g) : '') +
          '</div>'
        : '') +
      '</div><div class="about">' +
      (aimsOf(g).length
        ? '<section aria-label="Done when"><h2>' +
          (vision ? 'Reached when' : 'Done when') +
          '</h2>' +
          aimsMarkup(g, judging ? judged(g) : undefined) +
          (judging
            ? '<div class="acts">' + actButton('confirm', 'Yes, all of it', 'primary') + actButton('short', 'Not yet') + '</div>'
            : '') +
          '</section>'
        : '') +
      (g.brief
        ? '<div><div id="briefText" class="text' +
          (briefOpen || suggested ? '' : ' clamp') +
          '">' +
          rich(g.brief) +
          '</div>' +
          (suggested
            ? ''
            : '<button class="quiet" id="briefToggle" data-key="brief" aria-controls="briefText" aria-expanded="' +
              briefOpen +
              '">' +
              (briefOpen ? 'Show less' : 'Show more') +
              '</button>') +
          '</div>'
        : '') +
      '</div>',
  );
  fill($('goalHead'));
  fitBrief();
}
/** The goals of a vision, grouped by their first label, then what agents suggest and what is done. */
function renderLeading() {
  const { id, state, counts } = board.goal,
    vision = !board.goal.vision;
  $('leading').hidden = $('workToggle').hidden = !vision;
  $('goalBody').classList.toggle('vision', vision);
  // What agents did to test a vision or to find goals matters only when something went wrong.
  const shown = !vision || workOpen || side === 'assumptions' || !!openTask || counts.asking + counts.failed > 0;
  $('work').hidden = !shown;
  paint($('workToggle'), CHEVRON + 'Tests and searches');
  $('workToggle').setAttribute('aria-expanded', shown);
  if (!vision || !overview) return;
  const all = goalsOf(id),
    done = all.filter((g) => g.state === 'done'),
    ideas = suggestedFor(id),
    groups = new Map();
  for (const g of all) {
    if (g.state === 'done') continue;
    const name = g.labels[0] || '';
    groups.set(name, [...(groups.get(name) || []), g]);
  }
  const named = [...groups].sort(([a], [b]) => !a - !b || a.localeCompare(b)),
    head = (key, text, act = '') => [key, '<h3><span>' + esc(text) + '</span>' + act + '</h3>'],
    rows = (goals) => goals.map((g) => [g.id, goalMarkup(g)]),
    look = canChange() && state === 'active' ? '<button class="quiet" id="lookGoals" data-do="look">Look for more</button>' : '';
  $('addGoal').hidden = !canChange() || state === 'done';
  sync($('leadingRows'), [
    ...named.flatMap(([name, goals]) => [
      ...(name || named.length > 1 ? [head('label:' + name, name || 'Without a label')] : []),
      ...rows(goals),
    ]),
    ...(groups.size ? [] : [['none', '<p class="soft">No open goals. Add one, or start one that agents suggest.</p>']]),
    ...(ideas.length || look ? [head('ideas', 'Suggested by agents', look)] : []),
    ...ideas.map((i) => [i.goal, suggestionMarkup(i)]),
    ...(done.length ? [head('done', 'Done'), ...rows(done)] : []),
  ]);
}
$('workToggle').onclick = () => {
  workOpen = $('workToggle').getAttribute('aria-expanded') !== 'true';
  if (!workOpen) openTask = 0;
  renderGoal();
};
$('addGoal').onclick = () => openGoalDialog(null, null, goalId);
/** The aims that wait for the human. */
const judged = (g) =>
  g.watch.aims.flatMap((a, i) => (a.taste && !g.watch.results.some((r) => r.aim === i && r.met) ? i : []));
// The toggle is only useful for a brief that does not fit.
function fitBrief() {
  const text = $('briefText');
  if (!$('briefToggle')) return;
  const cut = text.scrollHeight > text.clientHeight + 1;
  $('briefToggle').hidden = !briefOpen && !cut;
  text.classList.toggle('faded', cut);
}
window.addEventListener('resize', fitBrief);
const leads = {
  'goal.created': () => 'Goal created.',
  'goal.accounts': (e) => e.text + '.',
  'goal.state': (e) => e.text + '.',
  'goal.finished': () => 'Goal finished.',
  'goal.merged': (e) => e.text + '.',
  'goal.allowed': (e) => e.text + '.',
  'goal.moved': (e) => e.text + '.',
  'watch.set': (e) => e.text + '.',
  'watch.ended': (e) => e.text + '.',
  'watch.holds': (e) => e.text + '.',
  'watch.fails': (e) => e.text + '.',
  'watch.stuck': () => 'Needs you.',
  'watch.asked': () => 'Your judgment is needed.',
  'goals.found': (e) => e.text + '.',
  'plan.proposed': () => 'Plan proposed.',
  'plan.approved': () => 'Plan approved.',
  'plan.rejected': () => 'Plan rejected.',
  'plan.started': () => 'Automatic.',
  'each.added': () => 'One task for each item.',
  'each.changed': () => 'Changed.',
  'each.continued': () => 'Continued.',
  'each.stopped': () => 'Stopped.',
  'rule.added': () => 'New rule.',
  'task.added': (e) => '#' + e.task + ' added.',
  'task.started': (e) => '#' + e.task + ' started.',
  'task.done': (e) => '#' + e.task + ' done.',
  'task.asked': (e) => '#' + e.task + ' asked a question.',
  'task.answered': (e) => '#' + e.task + ' answered.',
  'task.retry': (e) => '#' + e.task + ' will be tried again.',
  'task.returned': (e) => '#' + e.task + ' is back in the queue.',
  'task.limited': (e) => '#' + e.task + ' paused at a usage limit.',
  'task.failed': (e) => '#' + e.task + ' gave up.',
  'task.taken': (e) => 'You took over #' + e.task + ':',
  'task.cancelled': (e) => '#' + e.task + ' cancelled.',
  'task.ignored': (e) => '#' + e.task + ' landed.',
  note: (e) => 'Note from #' + e.task + ':',
};
function renderSide() {
  const { events, notes, assumed } = board,
    activity = side === 'activity';
  const row = (lead, text, at) =>
    '<li><span class="entryText"><strong>' +
    esc(lead) +
    '</strong> ' +
    words(text) +
    '</span><small>' +
    esc(ago(at, true)) +
    '</small></li>';
  $('tasks').hidden = side !== 'tasks';
  $('sidePanel').hidden = side === 'tasks';
  $('notesTab').innerHTML = 'Notes <small>' + (notes.length || '') + '</small>';
  $('assumptionsTab').innerHTML = 'Assumptions <small>' + (assumed.length || '') + '</small>';
  $('assumptionsTab').hidden = !assumed.length && board.goal.mode !== 'decide' && side !== 'assumptions';
  for (const name of sides) {
    const id = name + 'Tab',
      on = name === side;
    $(id).setAttribute('aria-selected', on);
    $(id).tabIndex = on ? 0 : -1;
    if (on) $('sidePanel').setAttribute('aria-labelledby', id);
  }
  if (side === 'tasks') return $('sideList').replaceChildren();
  sync(
    $('sideList'),
    activity
      ? events.map((e) => [
          'e' + e.id,
          row((leads[e.kind] || (() => e.kind))(e), /^(goal\.(state|merged|allowed|moved)|goals\.found|watch\.(?!stuck).*)$/.test(e.kind) ? '' : e.text, e.at),
        ])
      : side === 'notes'
        ? notes.map((n, i) => ['n' + i, row(n.task ? '#' + n.task : 'Note', n.text, n.at)]).reverse()
        : assumed.map((a) => [
            assumedKey(a),
            '<li><span class="entryText"><a href="#/goal/' +
              esc(goalId) +
              '/' +
              a.task +
              '">#' +
              a.task +
              '</a> ' +
              words(assumption(a)) +
              '</span><small>' +
              esc(ago(a.at, true)) +
              '</small>' +
              (canChange() ? '<div class="acts">' + actButton('correct', 'Correct this') + '</div>' : '') +
              '</li>',
          ]),
  );
  if (side === 'assumptions' && board.goal.assumptions) seeAssumptions();
  const count = { activity: events, notes, assumptions: assumed }[side].length;
  $('sideNote').textContent = count === 200 ? 'Showing the latest 200.' : count ? '' : 'Nothing yet.';
}
const sides = ['activity', 'notes', 'assumptions'];
/** An assumption without the word that marks it. */
const assumption = (a) => a.text.replace(/^Assumption:\s*(.?)/su, (_, first) => first.toUpperCase());
const assumedKey = (a) => ['a', a.at, a.task, a.text].join(':');
let seeing = false;
/** They are listed right now, so nobody has to be reminded of them. */
async function seeAssumptions() {
  if (seeing || document.hidden || !canChange()) return;
  seeing = true;
  try {
    await goalAction('seen-assumptions', { id: goalId });
    await reload();
  } catch (e) {
    toast(e.message);
  } finally {
    seeing = false;
  }
}
listen($('sideList'), (b) => {
  const row = b.closest('li');
  return [row, { ...goalTarget(), ...board.assumed.find((a) => assumedKey(a) === row.dataset.key) }];
});
function renderGoal() {
  if (!board || mode !== 'goal' || pressing()) return;
  $('goalGone').hidden = true;
  $('goalBody').hidden = false;
  const task = board.tasks.find((t) => t.n === openTask);
  // It is further down in a long list.
  if (openTask && !task && sought !== openTask) {
    sought = openTask;
    loadGoal();
  }
  if (task && reveal) {
    side = 'tasks';
    picked = groups.find(([, , states]) => states.includes(task.state))[0];
  }
  if (task && (full?.n !== task.n || full.updated !== task.updated)) loadTask(task.n, task.updated);
  renderHead();
  renderLeading();
  renderGroups();
  renderSide();
  if ($('shareDialog').open) renderShares();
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
  rest: board.goal.rest,
  suggested: board.goal.state === 'suggested',
  write: board.goal.write,
  check: board.goal.check,
  commands: board.goal.commands,
});
listen($('goalHead'), () => [$('goalHead'), goalTarget()]);
listen($('taskGroups'), (b) => {
  const row = b.closest('.task');
  if (!row) return [b.closest('.groupHead'), goalTarget()];
  const t = board.tasks.find((t) => t.n === Number(row.dataset.key));
  const { n, title, unlanded } = t;
  return [row, { ...goalTarget(), n, title, unlanded, session: full?.n === n ? full.session : '' }];
});
$('goalHead').addEventListener('click', (e) => {
  if (e.target.id === 'briefToggle') briefOpen = !briefOpen;
  else if (e.target.closest('#runsToggle')) runsOpen = !runsOpen;
  else return;
  renderHead();
});
$('taskGroups').addEventListener('click', (e) => {
  const b = e.target.closest('[data-open], [data-fold], [data-page]');
  if (!b) return;
  if (b.dataset.page) {
    const [id, from] = b.dataset.page.split(':');
    pages.set(id, Number(from));
    b.closest('.taskGroup').scrollIntoView({ block: 'start' });
    return loadGoal();
  }
  if (b.dataset.open) {
    leavePart();
    const n = Number(b.dataset.open);
    openTask = openTask === n ? 0 : n;
    // Drop a half-typed answer with the row that is being closed or left.
    empty($('taskGroups'));
  } else if (!unfolded.delete(b.dataset.fold)) unfolded.add(b.dataset.fold);
  renderGoal();
});
let filterTimer;
$('taskFilter').oninput = () => {
  clearTimeout(filterTimer);
  filterTimer = setTimeout(() => {
    pages.clear();
    loadGoal();
  }, 150);
};
$('goalTabs').onclick = (e) => {
  const tab = e.target.closest('[role=tab]');
  if (!tab) return;
  leavePart();
  side = sides.find((name) => tab.id === name + 'Tab') || 'tasks';
  if (groups.some(([id]) => id === tab.dataset.group)) picked = tab.dataset.group;
  renderGroups();
  renderSide();
};
$('goalTabs').onkeydown = (e) => {
  const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
  if (!step) return;
  const tabs = () => [...$('goalTabs').querySelectorAll('[role=tab]:not([hidden])')],
    at = (tabs().indexOf(document.activeElement) + step) % tabs().length;
  tabs().at(at).click();
  tabs().at(at).focus();
};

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
let formVision = false,
  edited = null,
  // What a new goal was filled in from, if not from what the human typed before.
  copied = null,
  before = '',
  reviewTouched = false,
  draft = {};
const drafted = ['goalName', 'goalBrief', 'goalTasks', 'goalEach', 'goalItems', 'goalLabels', 'repeatTask'];
const readRunners = () =>
  [...$('runnerRows').querySelectorAll('input')].flatMap((tick, i) => {
    if (!tick.checked || tick.disabled) return [];
    const { agent, profile, machine } = tick.dataset;
    return [{ agent, profile, model: modelOf(i).value.trim(), machine }];
  });
const modelOf = (i) => $('modelRows').children[i].querySelector('input');
// Whether the folder can be sent to other machines. Unknown counts as yes, since the server checks.
let repository = true,
  folderAsked = 0;
async function checkFolder(cwd) {
  const serial = ++folderAsked;
  if (!overview?.machines.length && !opensLate()) return;
  try {
    const v = await api('folder', { cwd });
    if (serial === folderAsked) repository = v.repository;
  } catch {
    return;
  }
  showCopy();
}
const sameKey = (a, b) => a.agent === b.agent && a.profile === b.profile && a.machine === b.machine;
/** Whether a goal may use both: a provider has one account. Another machine may be signed in to the same. */
function together(a, b) {
  if (a.agent !== b.agent || sameKey(a, b)) return true;
  const id = (r) => overview?.signed.find((s) => sameKey(s, r))?.id;
  return a.machine !== b.machine && !!id(a) && id(a) === id(b);
}
/** The same runners, with only the first account of each provider. */
const oneEach = (all) =>
  all?.filter((r) => together(all.find((x) => x.agent === r.agent), { ...r, machine: r.machine || '' }));
/** Where agents work cannot change once they did, unless they only start to edit now. */
const copiesFixed = () => !!edited?.started && (edited.write || edited.isolate);
const opensLate = () => !!edited?.started && !copiesFixed();
/** Say why an agent on another machine cannot be chosen. */
function showAway() {
  const apart = copiesFixed() ? edited.isolate : $('goalIsolate').checked;
  const why = !repository
    ? 'needs a folder in a Git repository'
    : $('goalWrite').checked && !apart
      ? 'needs an own copy for each task'
      : '';
  for (const note of $('runnerRows').querySelectorAll('.away')) {
    const tick = note.closest('.runnerRow').querySelector('input');
    tick.disabled = !!why || !tick.dataset.agent;
    note.textContent = [note.dataset.state, why].filter(Boolean).join(' · ');
  }
  showMore();
}
/** A model for each chosen agent, and what the folded options say. */
function showMore() {
  const ticks = [...$('runnerRows').querySelectorAll('input')];
  ticks.forEach((t, i) => ($('modelRows').children[i].hidden = !t.checked || t.disabled));
  $('checkField').hidden = !$('goalWrite').checked && !formVision;
  showEach();
  const models = readRunners()
      .map((r) => r.model)
      .filter(Boolean),
    commands = lines('goalCommands').length,
    check = $('goalCheck').value.trim();
  $('moreLine').textContent = [
    plural(Number($('goalAgents').value) || 0, 'agent') + ' at once',
    $('goalWrite').checked && (check ? 'check: ' + check : 'no check'),
    commands
      ? ($('goalWrite').checked ? '' : 'read-only, but ') + plural(commands, 'allowed command')
      : 'no allowed commands',
    models.length ? joined(models) : 'default models',
    $('goalTrust').checked && 'project’s Claude settings',
  ]
    .filter(Boolean)
    .join(' · ');
}
const lines = (id) =>
  $(id)
    .value.split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
$('moreOptions').oninput = showMore;
// The browser cannot point at a field that is folded.
$('goalForm').addEventListener(
  'invalid',
  (e) => {
    for (let box = e.target.closest('details'); box; box = box.parentElement.closest('details')) box.open = true;
  },
  true,
);
/** What the folded setup says, in the words of the one who chose it. */
function showSetup() {
  const vision = formVision,
    runners = readRunners(),
    n = $('startEach').checked ? items().length : lines('goalTasks').length;
  $('setupLine').textContent = [
    folderName($('goalFolder').value.trim() || settings.root || ''),
    runners.length ? joined([...new Set(runners.map(runnerName))]) : 'No agent chosen',
    vision ? '' : $('goalWrite').checked ? 'may edit files' : 'read-only',
  ]
    .filter(Boolean)
    .join(' · ');
  $('setupMore').textContent = [
    edited || vision
      ? ''
      : $('startPlan').checked
        ? 'An agent plans the tasks' + ($('goalMode').value === 'ask' ? ' and you approve them' : ' and they start at once')
        : $('startNone').checked
          ? 'Tested first'
          : $('startEach').checked
            ? 'The same task for ' + plural(n, 'item')
            : plural(n, 'task') + ' of your own',
    vision && 'Accounts, review and limits',
    edited && !vision && 'Labels, review and limits',
  ]
    .filter(Boolean)
    .join(', ');
}
$('goalForm').addEventListener('input', showSetup);
$('goalForm').addEventListener('change', showSetup);
/* While you are away: what each choice means. */
const modeHelp = {
  ask: '',
  start: 'Plans and follow-up tasks start without your approval. Merging stays with you.',
  decide:
    'Where something is unclear, agents choose what is easiest to undo and list it for you. Merging stays with you.',
};
function showMode() {
  const m = $('goalMode').value;
  $('modeHelp').textContent = modeHelp[m];
  $('modeHelp').hidden = $('budgetField').hidden = m === 'ask';
  $('planText').textContent =
    'A plan: an agent proposes the tasks' + (m === 'ask' ? ' and I approve them' : ' and they start at once');
}
$('goalMode').onchange = showMode;
/* Done when: the aims. */
const SPANS = [5, 15, 60, 360, 1440, 10080];
const VERIFIERS = { agent: 'An agent verifies', command: 'A command verifies', taste: 'I judge' };
const wordHints = {
  agent: 'What is true then? e.g. A new user gets through the setup alone',
  command: 'What this means',
  taste: 'e.g. The start page feels calm',
};
function addAim(a = {}) {
  const li = document.createElement('li'),
    by = a.taste ? 'taste' : a.command ? 'command' : 'agent';
  li.className = 'aimRow';
  li.innerHTML =
    '<input class="aimText" aria-label="Aim" maxlength="2000" autocomplete="off" value="' +
    esc(a.text) +
    '" /><select class="aimBy" aria-label="Who verifies it">' +
    Object.entries(VERIFIERS)
      .map(([key, name]) => '<option value="' + key + '"' + (key === by ? ' selected' : '') + '>' + name + '</option>')
      .join('') +
    '</select><button type="button" class="aimGone" aria-label="Remove this aim" title="Remove this aim"><svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12"><path d="M2 2l8 8M10 2l-8 8" /></svg></button>' +
    '<input class="aimCommand" aria-label="Command that passes" placeholder="e.g. cargo test" maxlength="2000" autocomplete="off" spellcheck="false" value="' +
    esc(a.command) +
    '" /><label class="check"><input type="checkbox" class="aimLive"' +
    (a.live ? ' checked' : '') +
    ' /> Only once the work is merged</label>';
  // A command says enough by itself. Words that an agent wrote for it stay.
  li.dataset.words = a.command && a.text ? 1 : '';
  $('aimRows').append(li);
  showAim(li);
  return li;
}
function showAim(li) {
  const by = li.querySelector('.aimBy').value,
    words = li.querySelector('.aimText');
  words.hidden = by === 'command' && !li.dataset.words;
  words.placeholder = wordHints[by];
  li.querySelector('.aimCommand').hidden = by !== 'command';
  li.querySelector('.aimLive').parentNode.hidden = by !== 'command' || !$('goalWrite').checked;
}
const readAims = () =>
  [...$('aimRows').children].flatMap((li) => {
    const by = li.querySelector('.aimBy').value,
      words = li.querySelector('.aimText'),
      text = words.hidden ? '' : words.value.trim(),
      command = by === 'command' ? li.querySelector('.aimCommand').value.trim() : '';
    if (by === 'command' ? !command : !text) return [];
    return { text, command, taste: by === 'taste', live: !!command && li.querySelector('.aimLive').checked };
  });
function showDone() {
  const vision = formVision,
    never = !vision && $('doneKind').value === 'never',
    any = readAims().length > 0,
    chosen = $('doneEvery').value;
  for (const li of $('aimRows').children) showAim(li);
  $('aimsBox').hidden = never;
  $('repeatField').hidden = !never;
  $('everyText').textContent = never ? 'Again' : 'Once all is true';
  const spans = [...new Set([...SPANS, edited?.watch?.minutes || copied?.watch?.minutes || 60])].sort((a, b) => a - b);
  paint(
    $('doneEvery'),
    (never ? '' : '<option value="0">' + (vision ? 'It is reached' : 'It is done') + '</option>') +
      spans.map((m) => '<option value="' + m + '">' + (never ? 'every ' : 'Test it again every ') + span(m) + '</option>').join(''),
  );
  $('doneEvery').value = chosen;
  if (!$('doneEvery').value) $('doneEvery').value = never ? 1440 : 0;
  $('doneEvery').parentNode.hidden = !never && !any;
  const lasts = never || (any && Number($('doneEvery').value) > 0);
  $('noneField').hidden = !lasts;
  if (!lasts && $('startNone').checked) $('startPlan').checked = true;
  $('doneHelp').textContent = never
    ? ''
    : vision
      ? 'While an aim is not met, agents look for goals that lead there. You decide which of them start.'
      : any
        ? 'Tested when all tasks are over: first the commands, which cost nothing, then by an agent, and last by you. While an aim is not met, more work starts.'
        : 'Without an aim, you say when it is done.';
  showStart();
}
$('aimRows').oninput = showDone;
$('aimRows').onclick = (e) => {
  const gone = e.target.closest('.aimGone');
  if (!gone) return;
  const li = gone.closest('li'),
    next = li.nextElementSibling || li.previousElementSibling;
  li.remove();
  (next?.querySelector('.aimGone') || $('addAim')).focus();
  showDone();
};
$('addAim').onclick = () => {
  addAim().querySelector('.aimText').focus();
  showDone();
};
$('doneEvery').onchange = showDone;
$('doneKind').onchange = () => {
  if ($('doneKind').value === 'never') $('startNone').checked = true;
  showDone();
};
/** What the form says: false if only the human knows. Without a change, nothing. */
function readDone() {
  const minutes = Number($('doneEvery').value);
  if (!formVision && $('doneKind').value === 'never') {
    const task = $('repeatTask').value.trim();
    if (!task) throw Error('Enter what the agent does each time.');
    return { minutes, aims: [], task };
  }
  const aims = readAims();
  if (aims.length) return { minutes, aims, task: '' };
  if (formVision) throw Error('Add at least one aim: what is true once the vision is reached?');
  return edited?.watch ? false : undefined;
}
/** The visions to choose from, and the labels that exist. */
function offerVisions(base) {
  const all = overview?.goals || [],
    visions = all.filter((g) => !g.vision && (g.state !== 'done' || g.id === base.vision)),
    labels = [...new Set(all.flatMap((g) => g.labels))].sort((a, b) => a.localeCompare(b)),
    pick = $('goalVision');
  pick.replaceChildren(...visions.map((v) => new Option(v.title, v.id)));
  // Nothing is guessed where there is a choice.
  if (!base.vision) pick.prepend(new Option('Choose one', ''));
  pick.value = base.vision || '';
  pick.disabled = pick.parentNode.hidden = formVision;
  $('labelsHelp').textContent = 'Separated by commas.' + (labels.length ? ' In use: ' + labels.slice(0, 12).join(', ') : '');
}
// A goal works where its vision does, unless the human says otherwise.
$('goalVision').onchange = () => {
  const v = overview.goals.find((g) => g.id === $('goalVision').value);
  if (!v || edited) return;
  $('goalFolder').value = v.cwd;
  checkFolder(v.cwd);
};
/* What the last new goal was created with: {runners, agents, limit, mode}. */
function lastUsed() {
  try {
    return JSON.parse(localStorage.tyrantGoal) || {};
  } catch {
    return {};
  }
}
async function loadFolders() {
  try {
    const { folders } = await api('folders');
    $('folders').replaceChildren(...folders.map((f) => new Option('', f)));
  } catch {
    // The field works without suggestions.
  }
}
const EXAMPLE = {
  isVision: true,
  title: 'Projects that are easy to pick up again',
  brief: 'After months away I want to continue on any of them within minutes. Suggest small steps.',
  watch: {
    aims: [
      { text: 'Every project says in its README what it is for and how to start it' },
      { text: 'Every project starts with one command' },
    ],
  },
};
/** The tasks of the open goal that the human wrote, or its items. Neither if it began with a plan. */
async function ownWork() {
  const { id } = board.goal,
    all = (await readGoal(id)).tasks;
  for (const [, , states] of groups)
    for (let from = PAGE; from < countOf(board.goal.counts, states); from += PAGE)
      all.push(...(await api('goal', { id, state: states[0], offset: from })).tasks);
  // One that moved meanwhile is there twice.
  const own = [...new Map(all.map((t) => [t.n, t])).values()].sort(byNumber);
  return {
    lines: own.filter((t) => t.item).map((t) => t.item),
    who: own.find((t) => t.item)?.who,
    tasks: own.some((t) => t.kind === 'plan') ? [] : own.filter((t) => t.kind === 'work' && !t.origin),
  };
}
/* The same task for many items */
const FIRST = 3;
let tryTouched = false;
const items = () => [...new Set(lines('goalItems'))];
function showEach() {
  const on = !edited && $('startEach').checked,
    n = on ? items().length : 0;
  if (!tryTouched) $('tryFirst').checked = n > 5;
  $('tryField').hidden = n <= FIRST;
  $('goalWhoField').hidden = !!edited || $('startPlan').checked || $('startNone').checked;
  $('eachLine').hidden = !n;
  $('eachLine').textContent =
    plural(n, 'task') +
    ($('goalReview').checked ? ' and ' + plural(n, 'review') : '') +
    ', ' +
    plural(Number($('goalAgents').value) || 0, 'agent') +
    ' at once' +
    (triesFirst(n) ? '. The first ' + FIRST + ' start now, the others when you say so.' : '');
}
const triesFirst = (n) => n > FIRST && $('tryFirst').checked;
function showStart() {
  $('ownTasks').hidden = !$('startTasks').checked;
  $('eachFields').hidden = !$('startEach').checked;
  showEach();
}
/** Whether so many agents may start. */
const maySpend = (n) =>
  n <= 50 ||
  confirm(
    'Start ' +
      (triesFirst(n) ? FIRST + ' of ' : '') +
      n +
      ' agent runs' +
      ($('goalReview').checked ? ', each with a review' : '') +
      '? They use your plans’ limits.' +
      (triesFirst(n) ? ' The others wait for you.' : ''),
  );
$('goalItems').oninput = showEach;
$('tryFirst').onchange = () => {
  tryTouched = true;
  showEach();
};
$('fillFiles').onclick = () => {
  $('filesRow').hidden = false;
  $('filesPattern').focus();
};
async function addFiles() {
  const pattern = $('filesPattern').value.trim();
  if (!pattern || $('addFiles').disabled) return;
  $('addFiles').disabled = true;
  try {
    const { files, text } = await api('files', { cwd: $('goalFolder').value.trim(), pattern }),
      old = items();
    const all = [...new Set([...old, ...files])];
    $('goalItems').value = all.join('\n');
    $('filesNote').textContent =
      (files.length ? plural(all.length - old.length, 'file') + ' added' : 'No file matches') + (text && '. ' + text);
    showEach();
  } catch (e) {
    $('filesNote').textContent = e.message;
  }
  $('addFiles').disabled = false;
}
$('addFiles').onclick = addFiles;
$('filesPattern').onkeydown = (e) => {
  if (e.key !== 'Enter' || e.isComposing) return;
  e.preventDefault();
  addFiles();
};
/** The settings of `goal`, or a new goal without one, which `from` may fill in. `vision` is what a new
    one leads to, and it works where that does. */
function openGoalDialog(goal = null, from = null, vision = '') {
  edited = goal;
  copied = from;
  formVision = goal || from?.id ? !(goal || from).vision : !!from?.isVision;
  const fresh = !goal && !from,
    open = (overview?.goals || []).filter((g) => !g.vision && g.state !== 'done'),
    home = fresh && (open.find((g) => g.id === vision) || (open.length === 1 && open[0]));
  const last = goal ? {} : lastUsed(),
    base = goal || from || (home ? { vision: home.id } : {});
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
  const inUse = (all, r) => all?.find((x) => sameKey(x, r));
  // Agents that are gone since then do not count. Without any, all on this computer are chosen.
  const known =
    [base.runners, oneEach(last.runners), home?.runners].find((all) => goal || options.some((r) => inUse(all, r))) ||
    oneEach(options.filter((r) => !r.machine));
  $('modelRows').innerHTML = options
    .map(
      (r) =>
        '<label class="inline"><span>' +
        esc(runnerName(r)) +
        '</span><input placeholder="Default" maxlength="120" autocomplete="off" spellcheck="false" value="' +
        esc(inUse(known, r)?.model) +
        '" /></label>',
    )
    .join('');
  $('runnerRows').innerHTML = options
    .map((r) => {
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
        (inUse(known, r) ? ' checked' : '') +
        ' /><span>' +
        esc(name) +
        (r.machine
          ? ' <small class="away" data-state="' +
            (state === 'connected' ? '' : machineStates[state][1].toLowerCase()) +
            '"></small>'
          : '') +
        '</span></label></div>'
      );
    })
    .join('');
  $('awayHelp').hidden = !machines.length;
  $('accountHelp').hidden = options.length === new Set(options.map((r) => r.agent)).size;
  const noun = formVision ? 'vision' : 'goal';
  $('goalForm').classList.toggle('vision', formVision);
  $('goalDialogTitle').textContent = goal ? (formVision ? 'Vision settings' : 'Goal settings') : 'New ' + noun;
  $('saveGoal').textContent = goal ? 'Save' : 'Create ' + noun;
  $('nameLabel').textContent = formVision ? 'What is the vision?' : 'What do you want?';
  $('briefLabel').textContent = formVision ? 'Why it matters' : 'What agents should know';
  $('goalBrief').placeholder = formVision
    ? 'Why does it matter? What is out of bounds? Every agent on its goals reads this.'
    : 'What to do, what not to touch, and which files matter.';
  $('goalName').value = goal || from ? base.title : draft.goalName || '';
  $('goalBrief').value = goal || from ? base.brief : draft.goalBrief || '';
  $('goalTasks').value = from ? (from.tasks || []).map((t) => t.title).join('\n') : draft.goalTasks || '';
  $('goalEach').value = from ? from.each || '' : draft.goalEach || '';
  $('goalItems').value = from ? (from.lines || []).join('\n') : draft.goalItems || '';
  $('filesRow').hidden = true;
  $('filesPattern').value = $('filesNote').textContent = '';
  tryTouched = false;
  $('goalFolder').value = goal ? goal.cwd : from ? from.cwd || settings.root : home ? home.cwd : defaultFolder();
  $('goalFolder').required = true;
  $('goalFolder').disabled = !!goal?.rooted;
  $('goalRoot').textContent = goal?.rooted
    ? 'Its work is in the repository of this folder. Duplicate it to work in another one.'
    : goal && formVision
      ? 'What agents suggested moves along. Goals that started stay where they are.'
      : 'Any folder in ' + settings.root;
  $('goalAgents').value = base.maxAgents || last.agents || 4;
  $('goalMode').value = base.mode || (last.mode in modeHelp ? last.mode : 'ask');
  $('goalBudget').value = base.budget || last.limit || 200;
  showMode();
  $('goalWrite').checked = !!base.write;
  $('goalIsolate').checked = base.write ? base.isolate : true;
  $('goalCheck').value = base.check || '';
  $('goalTrust').checked = !!base.trust;
  $('goalCommands').value = base.commands?.join('\n') || '';
  $('moreOptions').open = false;
  $('aimRows').replaceChildren();
  const aims = base.watch?.aims || (fresh && draft.aims) || [];
  for (const a of aims.length ? aims : [{}]) addAim(a);
  $('repeatTask').value = base.watch?.task ?? (fresh ? draft.repeatTask || '' : '');
  $('doneKind').value = $('repeatTask').value && !aims.length ? 'never' : 'aims';
  $('doneEvery').value = '';
  showDone();
  $('doneEvery').value = base.watch?.minutes || (fresh && draft.every) || ($('doneKind').value === 'never' ? 1440 : 0);
  offerVisions(base);
  $('goalLabels').value = base.labels?.join(', ') ?? (fresh ? draft.goalLabels || '' : '');
  $('isolateField').hidden = $('isolateHelp').hidden = copiesFixed();
  $('isolateFixed').hidden = !copiesFixed();
  $('isolateFixed').textContent = goal?.isolate
    ? 'Each task works in its own copy (Git worktree). Work collects on the branch ' + goal.branch + '.'
    : 'All tasks work directly in the folder.';
  repository = true;
  showCopy();
  before = JSON.stringify(readRunners());
  if (!goal?.repository) checkFolder(goal ? goal.cwd : $('goalFolder').value.trim());
  $('goalReview').checked = base.review ?? readRunners().length > 1;
  reviewTouched = base.review !== undefined;
  $('startField').hidden = !!goal;
  $(from?.lines?.length ? 'startEach' : from?.tasks?.length ? 'startTasks' : from?.watch?.minutes && !from.total ? 'startNone' : 'startPlan').checked = true;
  showDone();
  loadFolders();
  if (!goal) {
    // A copy keeps the agent that all its tasks had.
    const who = new Set((from?.tasks || []).map((t) => t.who || ''));
    loadLibrary().then(() => offerSaved('goalWho', readRunners(), from?.who || (who.size === 1 ? [...who][0] : '')));
  }
  $('goalError').textContent = '';
  // Settings are what this is opened for.
  $('setup').open = !!goal;
  showSetup();
  $('goalDialog').showModal();
}
// On the page of a vision or of one of its goals, a new goal is for that vision.
$('newGoal').onclick = () => openGoalDialog(null, null, (mode === 'goal' && board && (board.goal.vision || board.goal.id)) || '');
$('newVision').onclick = $('firstVision').onclick = $('addVision').onclick = () =>
  openGoalDialog(null, { isVision: true, title: '', brief: '', cwd: defaultFolder() });
$('tryExample').onclick = () => openGoalDialog(null, EXAMPLE);
$('goalDialog').onclose = () => {
  if (edited || copied) return;
  draft = { ...Object.fromEntries(drafted.map((id) => [id, $(id).value])), aims: readAims(), every: $('doneEvery').value };
};
$('runnerRows').onchange = (e) => {
  // Another account of the same provider comes instead.
  if (e.target.checked)
    for (const tick of $('runnerRows').querySelectorAll('input:checked'))
      if (!together(tick.dataset, e.target.dataset)) tick.checked = false;
  offerSaved('goalWho', readRunners());
  if (!reviewTouched) $('goalReview').checked = readRunners().length > 1;
  showMore();
};
function showCopy() {
  $('copyField').hidden = !$('goalWrite').checked || (opensLate() && !repository);
  showAway();
}
$('goalWrite').onchange = () => {
  showCopy();
  showDone();
};
$('goalIsolate').onchange = showCopy;
let folderTimer;
$('goalFolder').oninput = () => {
  clearTimeout(folderTimer);
  folderTimer = setTimeout(() => checkFolder($('goalFolder').value.trim()), 250);
};
$('goalReview').onchange = () => {
  reviewTouched = true;
  showEach();
};
$('startNone').onchange = $('startPlan').onchange = $('startTasks').onchange = $('startEach').onchange = showStart;
$('goalForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveGoal'), $('goalError'), async () => {
    const runners = readRunners();
    if (!runners.length) {
      $('setup').open = true;
      throw Error('Choose at least one agent.');
    }
    const data = {
      title: $('goalName').value.trim(),
      brief: $('goalBrief').value,
      maxAgents: Number($('goalAgents').value),
      write: $('goalWrite').checked,
      review: $('goalReview').checked,
      check: $('goalCheck').value.trim(),
      commands: lines('goalCommands'),
      trust: $('goalTrust').checked,
      mode: $('goalMode').value,
      budget: Number($('goalBudget').value),
      watch: readDone(),
      ...(!formVision && {
        vision: $('goalVision').value,
        labels: $('goalLabels').value.split(',').map((l) => l.trim()).filter(Boolean),
      }),
    };
    if (formVision) data.write = false;
    // Edits that are allowed later get copies by themselves, if the folder is in a repository.
    if (opensLate()) {
      if (!$('goalIsolate').checked) data.isolate = false;
    } else if (!copiesFixed()) data.isolate = data.write && $('goalIsolate').checked;
    if (edited) {
      // Runners this dialog cannot show stay as they are, unless the rows were changed.
      if (JSON.stringify(runners) !== before) data.runners = runners;
      const cwd = $('goalFolder').value.trim();
      if (cwd !== edited.cwd) data.cwd = cwd;
      await goalAction('update', { id: edited.id, ...data });
      $('goalDialog').close();
      await reload();
      return;
    }
    const vision = formVision,
      plan = !vision && $('startPlan').checked,
      many = !vision && $('startEach').checked,
      each = { task: $('goalEach').value.trim(), items: items(), tryFirst: triesFirst(items().length), agent: $('goalWho').value };
    const tasks = lines('goalTasks').map((title) => ({ title, agent: $('goalWho').value }));
    if (many && !each.task) throw Error('Enter the task for each item.');
    if (many && !each.items.length) throw Error('Enter at least one item.');
    if (!vision && !plan && !many && !tasks.length && !$('startNone').checked) throw Error('Enter at least one task.');
    if (many && !maySpend(each.items.length)) return;
    const { id } = await goalAction('create', {
      ...data,
      runners,
      cwd: $('goalFolder').value.trim(),
      plan,
      ...(many ? { each } : { tasks: !vision && $('startTasks').checked ? tasks : [] }),
    });
    localStorage.tyrantGoal = JSON.stringify({
      runners,
      agents: data.maxAgents,
      limit: data.budget,
      mode: $('goalMode').value,
    });
    for (const field of drafted) $(field).value = '';
    $('aimRows').replaceChildren();
    $('goalDialog').close();
    go('#/goal/' + id);
  });
};
let taskGoal = '';
/** A new task, or one that corrects the assumption `wrong`. */
function openTaskDialog(goal, wrong = null) {
  taskGoal = goal;
  $('taskForm').reset();
  $('ruleField').hidden = !wrong;
  if (wrong) {
    const text = assumption(wrong);
    $('taskName').value = 'Correct: ' + text.slice(0, 80);
    $('taskBrief').value =
      'Task ' + wrong.task + ' was done on this assumption: ' + text + '\n\nThat is not right. Change the work so that ';
  }
  loadLibrary().then(() => offerSaved('taskWho', board?.goal.id === goal ? board.goal.runners : null, ''));
  $('taskError').textContent = '';
  $('taskDialog').showModal();
  // What is right comes at the end.
  if (wrong) $('taskBrief').focus();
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
      rule: $('taskRule').value.trim(),
      agent: $('taskWho').value,
    });
    $('taskDialog').close();
    await reload();
  });
};
let eachGoal = '';
/** The instruction for the items that have not started. */
async function openEachDialog({ goal, rest }) {
  eachGoal = goal;
  $('eachTask').value = '';
  $('eachScope').textContent =
    '{item} stands for the item. The other ' + plural(rest, 'task') + ' start with this. Those that were tried stay as they are.';
  $('eachError').textContent = '';
  try {
    $('eachTask').value = (await api('goal', { id: goal })).goal.each;
  } catch (e) {
    return toast(e.message);
  }
  $('eachDialog').showModal();
}
$('eachForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveEach'), $('eachError'), async () => {
    await goalAction('continue', { id: eachGoal, task: $('eachTask').value.trim() });
    $('eachDialog').close();
    await reload();
  });
};

/* Sharing */

/** What the human has to do next, and what to copy for it. */
function shareStep(s) {
  if (!s.listening) return ['Start Tyrant with --share 4318.', '--share 4318'];
  if (!s.installed || !s.connected) return ['Turn on Tailscale on this computer.'];
  if (!s.served) return ['Run:', 'tailscale serve --bg ' + s.listening];
  return ['Send them this link:', s.url + 'g/' + goalId];
}
const copyRow = ([text, code]) =>
  '<p>' +
  esc(text) +
  '</p>' +
  (code
    ? '<div class="copyRow"><code>' + esc(code) + '</code><button type="button" data-text="' + esc(code) + '">Copy</button></div>'
    : '');
let shareAsked = 0;
async function loadShareStatus(refresh = false) {
  const serial = ++shareAsked;
  let s;
  try {
    s = await api('share-status', { refresh });
  } catch (e) {
    if (serial === shareAsked) $('shareStatus').textContent = e.message;
    return;
  }
  if (serial !== shareAsked) return;
  const reset = 'tailscale serve reset';
  const warning = (text) => '<div class="warning">' + copyRow([text, reset]) + '</div>';
  $('shareStatus').innerHTML =
    (s.raw
      ? warning(
          'Tailscale passes connections on as they are: whoever gets here can pretend to be someone else. Turn it off:',
        )
      : s.funnel
        ? warning(
            'Funnel is on: this address is reachable from the internet. Visitors from there are refused, but turn it off:',
          )
        : '') +
    copyRow(shareStep(s)) +
    '<p class="sub">The other person needs to be in your Tailscale network, or accept a share of this computer. Tailscale lets them sign in with Google.</p>' +
    '<button type="button" class="quiet" id="shareAgain">Check again</button>';
}
function renderShares() {
  const { shares } = board;
  $('noShares').hidden = shares.length > 0;
  sync(
    $('shareRows'),
    shares.map((s) => [
      s.login,
      '<li><div class="ruleText"><span>' +
        esc(s.login) +
        '</span><small>' +
        [s.seen ? 'last opened ' + ago(s.seen) : 'not opened yet', s.notes && 'with notes', s.changes && 'with code changes']
          .filter(Boolean)
          .join(' · ') +
        '</small></div><button class="quiet" aria-label="Remove ' +
        esc(s.login) +
        '">Remove</button></li>',
    ]),
  );
}
function openShareDialog() {
  $('shareForm').reset();
  $('shareError').textContent = '';
  // Only a goal with a branch has changes of its own.
  $('shareChanges').disabled = !board.goal.isolate;
  $('shareStatus').innerHTML = '<p class="sub">Looking at Tailscale…</p>';
  renderShares();
  $('shareDialog').showModal();
  $('shareLogin').focus();
  loadShareStatus();
}
$('phoneStatus').onclick = $('shareStatus').onclick = async (e) => {
  if (e.target.id === 'shareAgain') {
    e.target.disabled = true;
    return loadShareStatus(true);
  }
  const { text } = e.target.dataset;
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    e.target.textContent = 'Copied';
  } catch {
    e.target.textContent = 'Copy failed';
  }
};
$('shareRows').onclick = async (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  b.disabled = true;
  try {
    await goalAction('unshare', { id: goalId, login: b.closest('li').dataset.key });
  } catch (e) {
    $('shareError').textContent = e.message;
  }
  b.disabled = false;
  await reload();
  $('shareLogin').focus();
};
$('shareForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveShare'), $('shareError'), async () => {
    await goalAction('share', {
      id: goalId,
      login: $('shareLogin').value,
      notes: $('shareNotes').checked,
      changes: $('shareChanges').checked,
    });
    $('shareForm').reset();
    await reload();
  });
};

/* The library of saved agents */

let library = [],
  savedEdited = null;
/** What is there before the human saved any: ways of working, not roles in a team. */
const STARTERS = [
  {
    name: 'Find the cause',
    good: 'A bug or failure whose cause nobody knows yet',
    how: 'Reproduce the problem first, with the smallest case you can. Then narrow it down by testing one guess at a time, and keep what each test showed.\nReport the cause with the evidence for it: the file and line, and the output that proves it. Say what you ruled out. If you only suspect something, say so.\nDo not fix it. Propose the fix as a task.',
  },
  {
    name: 'Check claims',
    good: 'Making sure that a document, report or comment is true',
    how: 'List every statement that can be checked. Check each against the code, the data or the source it names, never against memory.\nReport each one as true, false or not shown, with where you looked. Put the false ones first.\nDo not correct anything yourself.',
  },
  {
    name: 'Cover with tests',
    good: 'Code that works but has too few tests',
    how: 'Find what would break without anyone noticing, and test that first. Follow the style and tools of the tests that are there.\nEach test must fail if the behaviour breaks: change the code for a moment to see it fail, then change it back.\nDo not change the code under test. If you find a bug, report it as a task.',
    write: true,
  },
  {
    name: 'Make it smaller',
    good: 'Code that is longer or more complicated than its job needs',
    how: 'Remove what is unused, repeated or more general than needed. The behaviour stays exactly the same.\nRun the tests before you start and after each step. Where there are none, leave risky parts alone and say which.\nReport how many lines went and what you left.',
    write: true,
  },
  {
    name: 'Write for readers',
    good: 'Documentation, guides and messages that people will read',
    how: 'Begin with what the reader wants to do. Use short sentences and plain words, one idea at a time, and real examples.\nCheck every command, name and number against the project. Leave out what the reader does not need.\nKeep the tone and structure of the documents that are there.',
    write: true,
  },
];
async function loadLibrary() {
  try {
    ({ agents: library } = await api('agents'));
  } catch (e) {
    toast(e.message);
  }
}
/** Fill a list of saved agents with those that these runners can be. Without any it is hidden. */
function offerSaved(id, runners, chosen = $(id).value) {
  const fits = library.filter((a) => !a.agent || !runners || runners.some((r) => r.agent === a.agent));
  $(id).replaceChildren(new Option('Any agent', ''), ...fits.map((a) => new Option(a.name + ' – ' + a.good, a.name)));
  $(id).value = fits.some((a) => a.name === chosen) ? chosen : '';
  $(id).closest('.whoField').hidden = !fits.length;
}
function showLibrary() {
  $('noSaved').hidden = library.length > 0;
  $('addStarters').hidden = !canChange();
  sync(
    $('savedRows'),
    library.map((a) => [
      String(a.id),
      '<li><div class="ruleText"><strong>' +
        esc(a.name) +
        '</strong><span>' +
        esc(a.good) +
        '</span><small>' +
        esc(
          [
            a.agent ? a.agent + (a.model && ', ' + a.model) : 'Any provider',
            a.write ? 'may edit files' : 'read-only',
            a.open && plural(a.open, 'open task'),
            a.fresh && a.passed + ' of ' + plural(a.fresh, 'task') + ' passed first time',
            a.before && 'before the last change ' + a.before.passed + ' of ' + a.before.fresh,
          ]
            .filter(Boolean)
            .join(' · '),
        ) +
        '</small></div>' +
        (canChange()
          ? '<div>' +
            (a.before ? actButton('back', 'Go back', 'quiet') : '') +
            actButton('edit', 'Edit', 'quiet') + actButton('delete', 'Delete', 'quiet') +
            '</div>'
          : '') +
        '</li>',
    ]),
  );
}
/** The form for `agent`, for a new one, or none. */
function editSaved(agent = null, open = !!agent) {
  savedEdited = agent;
  $('savedForm').hidden = !open;
  $('addSaved').hidden = open || !canChange();
  $('savedTitle').textContent = agent ? 'Change “' + agent.name + '”' : 'New saved agent';
  $('savedName').value = agent?.name || '';
  $('savedGood').value = agent?.good || '';
  $('savedHow').value = agent?.how || '';
  $('savedAgent').value = agent?.agent || '';
  $('savedModel').value = agent?.model || '';
  $('savedWrite').checked = !!agent?.write;
  $('savedError').textContent = '';
  $('savedAgent').onchange();
  if (open) $('savedName').focus();
}
// A model belongs to a provider.
$('savedAgent').onchange = () => {
  $('savedModel').disabled = !$('savedAgent').value;
  if (!$('savedAgent').value) $('savedModel').value = '';
};
/** With `draft`, the form has other instructions for one of them. */
async function openLibrary(draft = null) {
  await loadLibrary();
  showLibrary();
  const agent = library.find((a) => a.id === draft?.id);
  editSaved(agent && { ...agent, how: draft.how });
  $('libraryDialog').showModal();
  if (agent) $('savedHow').focus();
}
$('openLibrary').onclick = () => openLibrary();
$('addSaved').onclick = () => editSaved(null, true);
$('cancelSaved').onclick = () => editSaved();
$('addStarters').onclick = async () => {
  $('addStarters').disabled = true;
  try {
    for (const agent of STARTERS) await goalAction('save-agent', agent);
  } catch (e) {
    toast(e.message);
  }
  $('addStarters').disabled = false;
  await loadLibrary();
  showLibrary();
};
$('savedRows').onclick = async (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  const agent = library.find((a) => String(a.id) === b.closest('li').dataset.key);
  if (b.dataset.do === 'edit') return editSaved(agent);
  if (b.dataset.do === 'back') {
    if (!confirm('Return “' + agent.name + '” to its instructions before the last change?')) return;
    try {
      await goalAction('restore-agent', { agentId: agent.id });
    } catch (e) {
      toast(e.message);
    }
    editSaved();
    await loadLibrary();
    return showLibrary();
  }
  const open = agent.open ? ' Its ' + plural(agent.open, 'open task') + ' will still use it.' : '';
  if (!confirm('Delete “' + agent.name + '”?' + open)) return;
  try {
    await goalAction('remove-agent', { agentId: agent.id });
  } catch (e) {
    toast(e.message);
  }
  if (savedEdited?.id === agent.id) editSaved();
  await loadLibrary();
  showLibrary();
};
$('savedForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveSaved'), $('savedError'), async () => {
    await goalAction('save-agent', {
      ...(savedEdited ? { agentId: savedEdited.id } : {}),
      name: $('savedName').value.trim(),
      good: $('savedGood').value.trim(),
      how: $('savedHow').value.trim(),
      agent: $('savedAgent').value,
      model: $('savedModel').value.trim(),
      write: $('savedWrite').checked,
    });
    editSaved();
    await loadLibrary();
    showLibrary();
  });
};
/* A session can start as one of them: it sets the form, and its instructions follow the task. */
const launchedAs = () => library.find((a) => a.name === $('launchWho').value);
$('launchWho').onchange = () => {
  const a = launchedAs();
  if (!a) return;
  if (a.agent) {
    $('agent').value = a.agent;
    $('model').value = a.model;
  }
  $('write').checked = a.write;
  access();
};

/* Rules */

let rules = [],
  ruleEdited = null;
async function loadRules() {
  try {
    ({ rules } = await api('rules'));
  } catch (e) {
    return toast(e.message);
  }
  $('noRules').hidden = rules.length > 0;
  sync(
    $('ruleRows'),
    rules.map((r) => [
      String(r.id),
      '<li' +
        (r.enabled ? '' : ' class="paused"') +
        '><div class="ruleText"><span>' +
        esc(r.text) +
        '</span><small>' +
        (r.enabled ? '' : 'Paused · ') +
        (r.folder ? 'In ' + esc(r.folder) : 'Everywhere') +
        ' · since ' +
        new Date(r.created).toLocaleDateString('en', { day: 'numeric', month: 'short', year: 'numeric' }) +
        '</small></div>' +
        (canChange()
          ? '<div>' +
            actButton('edit', 'Edit', 'quiet') +
            actButton('pause', r.enabled ? 'Pause' : 'Resume', 'quiet') +
            actButton('delete', 'Delete', 'quiet') +
            '</div>'
          : '') +
        '</li>',
    ]),
  );
}
/** The form for a new rule, or for `rule`. */
function editRule(rule = null) {
  ruleEdited = rule;
  $('ruleForm').hidden = !canChange();
  // An answer has two parts.
  const asks = !!rule?.question;
  $('ruleTextField').hidden = asks;
  $('ruleAnswerFields').hidden = !asks;
  $('ruleText').required = !asks;
  $('ruleQuestion').required = $('ruleAnswer').required = asks;
  $('ruleText').value = (!asks && rule?.text) || '';
  $('ruleQuestion').value = rule?.question || '';
  $('ruleAnswer').value = asks ? rule.answer : '';
  $('ruleFolder').value = rule?.folder || '';
  $('ruleName').textContent = rule ? 'Change the rule' : 'New rule';
  $('saveRule').textContent = rule ? 'Save' : 'Add rule';
  $('cancelRule').hidden = !rule;
  $('ruleError').textContent = '';
  if (rule) $(asks ? 'ruleAnswer' : 'ruleText').focus();
}
/* The same page on the human's own devices */
async function loadPhone(refresh) {
  const box = $('phoneStatus'),
    step = (text, code) => copyRow([text, code]);
  box.innerHTML = '<p class="sub">Looking at Tailscale…</p>';
  try {
    const s = await api('phone-status', { refresh });
    box.innerHTML = !s.installed
      ? step('Install Tailscale on this computer and on your phone, and sign in to the same account on both.')
      : !s.connected
        ? step('Turn on Tailscale on this computer.')
        : !s.listening
          ? step('Start Tyrant with one more option:', '--phone 4319')
          : s.url?.startsWith('https:')
            ? step('Turn on Tailscale on your phone and open this address. Your browser can add it to the home screen.', s.url)
            : step('Run this once in a terminal on this computer:', 'tailscale serve --bg --https=8443 ' + s.listening);
    if (s.raw)
      box.innerHTML = step('Tailscale passes connections on as they are, so nobody can be recognized and Tyrant lets nobody in. Turn it off:', 'tailscale serve reset');
    else if (s.funnel)
      box.innerHTML += step('This address is also reachable from the internet. Visitors from there are refused, but turn it off:', 'tailscale funnel reset');
  } catch (e) {
    box.textContent = e.message;
  }
}
$('openPhone').onclick = () => {
  $('phoneDialog').showModal();
  loadPhone(false);
};
$('phoneAgain').onclick = () => loadPhone(true);
$('openRules').onclick = async () => {
  await loadRules();
  editRule();
  loadFolders();
  $('rulesDialog').showModal();
};
$('cancelRule').onclick = () => editRule();
$('ruleRows').onclick = async (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  const rule = rules.find((r) => String(r.id) === b.closest('li').dataset.key),
    verb = b.dataset.do;
  if (verb === 'edit') return editRule(rule);
  if (verb === 'delete' && !confirm('Delete the rule “' + rule.text + '”?')) return;
  try {
    if (verb === 'delete') await goalAction('remove-rule', { rule: rule.id });
    else await goalAction('update-rule', { rule: rule.id, enabled: !rule.enabled });
  } catch (e) {
    toast(e.message);
  }
  if (ruleEdited?.id === rule.id) editRule();
  await loadRules();
};
$('ruleForm').onsubmit = (e) => {
  e.preventDefault();
  submit($('saveRule'), $('ruleError'), async () => {
    const data = {
      ...(ruleEdited?.question
        ? { question: $('ruleQuestion').value.trim(), answer: $('ruleAnswer').value.trim() }
        : { text: $('ruleText').value.trim() }),
      folder: $('ruleFolder').value.trim(),
    };
    if (ruleEdited) await goalAction('update-rule', { rule: ruleEdited.id, ...data });
    else await goalAction('add-rule', data);
    editRule();
    await loadRules();
  });
};

/* The scorecard */

const problems = {
  rejected: 'Rejected in review',
  check: 'Check failed',
  conflict: 'Conflict with other work',
  failed: 'Agent failed',
};
$('openScores').onclick = async () => {
  let scores;
  try {
    ({ scores } = await api('scores', { days: 30 }));
  } catch (e) {
    return toast(e.message);
  }
  const cell = (name, text) => '<td data-name="' + name + '">' + esc(text) + '</td>';
  $('scoreRows').innerHTML = scores
    .map(
      (s) =>
        '<tr>' +
        cell('', s.agent + ' · ' + s.model) +
        cell('Tasks', s.tasks) +
        cell('Passed first time', s.fresh < 10 ? 'too few' : Math.round(100 * s.share) + '%') +
        cell('Median time', s.minutes === null ? '–' : s.minutes < 1 ? 'under 1 min' : Math.round(s.minutes) + ' min') +
        cell('Most common problem', s.problem ? problems[s.problem] + ' (' + s.results[s.problem] + ')' : s.tasks ? 'None' : '–') +
        '</tr>',
    )
    .join('');
  $('scores').hidden = !scores.length;
  $('noScores').hidden = scores.length > 0;
  $('scoresDialog').showModal();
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
  if (mode === 'sessions' || resting()) return;
  loadOverview();
  if (document.hidden) return;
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
