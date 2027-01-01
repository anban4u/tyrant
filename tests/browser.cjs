/* Run with python3 tests/smoke.py node tests/browser.cjs, with Playwright on NODE_PATH.
   Arguments: the address, the width and the part: all, machines, attention, each, library, share or phone. */
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { ids = {}, ended, scale, show, waits, root, port, folder } = JSON.parse(process.env.TYRANT_GOALS);
const width = Number(process.argv[3]);
(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage({ viewport: { width, height: width === 390 ? 844 : 880 } });
    const errors = [];
    page.on('pageerror', (e) => errors.push(e.message));
    page.on('console', (m) => {
      if (m.type() === 'error') errors.push(m.text());
    });
    page.setDefaultTimeout(9000);
    const confirmed = [];
    page.on('dialog', (d) => {
      confirmed.push(d.message());
      d.accept();
    });
    // A person opens the menu, the folded part or the card that hides something before using it.
    const unfold = async (target) => {
      const el = target.first();
      await el.waitFor({ state: 'attached' });
      for (let i = 0; i < 4; i++) {
        const lid = await el.evaluateHandle((n) => {
          const inside = n.closest('summary') ? n.closest('summary').parentElement.parentElement : n.matches('.card') ? n : n.parentElement;
          const all = [];
          for (let at = inside; at; at = at.parentElement)
            if (at.matches('details:not([open])')) all.unshift(at.querySelector(':scope > summary'));
            else if (at.matches('.card:not(.open)')) all.unshift(at.querySelector('.cardTitle'));
          return all[0] || null;
        });
        if (!lid.asElement()) return;
        await lid.asElement().click();
      }
    };
    const Locator = Object.getPrototypeOf(page.locator('body'));
    for (const name of ['click', 'fill', 'check', 'uncheck', 'selectOption', 'innerText', 'scrollIntoViewIfNeeded', 'waitFor']) {
      const plain = Locator[name];
      Locator[name] = async function (...args) {
        if (this.page() === page && !(name === 'waitFor' && args[0]?.state)) await unfold(this);
        return plain.apply(this, args);
      };
      if (name !== 'waitFor' && name !== 'scrollIntoViewIfNeeded') page[name] = (sel, ...args) => page.locator(sel).first()[name](...args);
    }
    const click = (sel) => page.click(sel);
    // Machines and accounts are behind what the top says about them.
    const hosts = async () => (await page.locator('#hostsDialog').isVisible()) || (await click('#connection'));
    const leave = () => click('#hostsDialog [data-close]');
    const tasksTab = () => click('#groupTabs [role=tab]');
    async function back() {
      if (await page.locator('#back').isVisible()) await click('#back');
    }
    const select = async (text) => {
      await back();
      await page.locator('.agent').filter({ hasText: text }).first().click();
    };
    const shot = async (name) => {
      if (process.env.TYRANT_SCREENSHOTS)
        await page.screenshot({
          path: process.env.TYRANT_SCREENSHOTS + '/' + name + width + '.png',
        });
    };
    const fits = async () =>
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width);
    const pickLabel = async (label) => {
      await click('#filters');
      await click('#rail [data-label="' + label + '"]');
      assert.ok(await page.locator('#rail').isVisible());
      await click('#closeRail');
      assert.ok(!(await page.locator('#rail').isVisible()));
    };
    // The same requests the page makes.
    const api = (name, data = {}) =>
      page.evaluate(([name, data]) => window.eval('api')(name, data), [name, data]);
    const until = async (test) => {
      const end = Date.now() + 20000;
      while (Date.now() < end) {
        const v = await test();
        if (v) return v;
        await page.waitForTimeout(100);
      }
      throw Error('Timed out: ' + test);
    };
    const at = (hash) => page.waitForFunction((hash) => location.hash === hash, hash);
    const card = (kind, id) => page.locator('#inbox [data-key^="' + kind + ':' + id + ':"]');
    const gone = (locator) => locator.waitFor({ state: 'detached' });
    const row = (n) => page.locator('.task[data-key="' + n + '"]');
    const fitsIn = async (sel) => {
      await fits();
      const [wide, room] = await page.$eval(sel, (el) => [el.scrollWidth, el.clientWidth]);
      assert.ok(wide <= room, sel + ' scrolls sideways: ' + wide + ' > ' + room);
    };
    // Everything that can be clicked is tall enough and has a name.
    const targets = async (sel) => {
      const small = await page.$$eval(
        sel + ' :is(button, a, input:not([type=checkbox], [type=radio]))',
        (all, least) =>
          all
            // All of a closed card opens it, and the title of an open one does nothing.
            .filter((el) => el.offsetParent && !el.matches('.cardTitle'))
            .filter(
              (el) =>
                el.getBoundingClientRect().height < least ||
                !(el.textContent.trim() || el.getAttribute('aria-label') || el.labels?.length),
            )
            .map((el) => el.outerHTML.slice(0, 120)),
        width === 390 ? 40 : 32,
      );
      assert.deepEqual(small, []);
    };

    // Show the page what the server never said. `change` gets the overview.
    const pretend = async (change) => {
      await page.route('**/api/overview', async (route) => {
        const response = await route.fetch();
        await route.fulfill({ response, json: change(await response.json()) });
      });
      await page.evaluate(() => window.eval('loadOverview')());
    };
    const honest = () => page.unroute('**/api/overview');
    const create = (data) =>
      page.evaluate(
        (data) =>
          window
            .eval('goalAction')('create', { vision: window.eval('overview').goals.find((g) => !g.vision)?.id, ...data })
            .then((v) => v.id),
        data,
      );
    // A vision shows only some of its goals at first.
    const allGoals = async () => {
      await page.waitForSelector('#goalRows .vision');
      while (await page.locator('#goalRows [data-all]').count()) await click('#goalRows [data-all]');
    };
    const idea = (id) => page.locator('#goalRows .suggestion[data-goal="' + id + '"]');
    const suggest = (title, more = {}) =>
      create(
        {
          title,
          brief: 'Every test runs in parallel.\nNothing else changes.',
          cwd: '.',
          runners: [{ agent: 'Codex', profile: '', model: '' }],
          suggested: true,
          by: 'Claude Code session 7f3a',
          ...more,
        },
      );
    const more = () => click('#moreOptions summary');

    const finished = (count) =>
      page.waitForFunction(
        (count) => document.querySelectorAll('[data-key=done] .task').length === count,
        count,
        { timeout: 20000 },
      );

    // Another machine: added here, chosen for a goal, and out of reach while an agent works there.
    async function machines() {
      await page.goto(process.argv[2] + '/#/command');
      await hosts();
      await page.waitForSelector('#addMachine');
      assert.equal(await page.locator('.machine').count(), 0);
      // Nothing is here yet, except a way to begin.
      await pretend((v) => ({ ...v, accounts: [] }));
      await page.waitForSelector('#hostsText:text-is("This computer · 0 of 64 agents running")');
      await fitsIn('#hostsDialog');
      await targets('#hostsDialog');
      await leave();
      assert.equal(await page.locator('#noGoals li').count(), 3);
      await fitsIn('#command');
      await targets('#command');
      await shot('empty');
      await honest();
      await click('#tryExample');
      assert.equal(await page.innerText('#goalDialogTitle'), 'New vision');
      assert.equal(await page.inputValue('#goalName'), 'Projects that are easy to pick up again');
      assert.equal(await page.locator('.aimText').count(), 2);
      assert.match(await page.inputValue('#goalFolder'), /\/workspace$/);
      assert.ok(!(await page.locator('#goalVision').isVisible()));
      assert.match(await page.innerText('#moreLine'), /^4 agents at once · no allowed commands · default models$/);
      await click('#goalDialog [data-close]');
      await click('#firstVision');
      assert.equal(await page.inputValue('#goalName'), '');
      await click('#goalDialog [data-close]');
      // A goal needs a vision to lead to.
      assert.ok(await page.evaluate(() => document.querySelector('#newGoal').hidden));
      const top = await create({
        title: 'A tidy loft',
        vision: '',
        cwd: '.',
        runners: [{ agent: 'Codex', profile: '', model: '' }],
        watch: { minutes: 0, task: '', aims: [{ text: 'It is tidy', command: '', taste: true, live: false }] },
      });
      await page.evaluate((id) => window.eval('goalAction')('state', { id, state: 'paused' }), top);
      await page.waitForSelector('#goalRows .vision:has-text("A tidy loft")');
      assert.ok(!(await page.locator('#noGoals').isVisible()));
      await hosts();
      await click('#addMachine');
      await targets('#machineDialog');
      await page.fill('#machineName', 'no alias');
      await click('#saveMachine');
      await page.waitForSelector('#machineError:text("Use an SSH alias")');
      errors.length = 0;
      await shot('addmachine');
      await page.fill('#machineName', 'loft');
      await page.fill('#machineSlots', '6');
      await click('#saveMachine');
      await page.waitForSelector('#machineDialog', { state: 'hidden' });
      await page.waitForSelector('#hostsText:text("2 machines")');
      const loft = page.locator('.machine').filter({ hasText: 'loft' });
      await loft.locator('.pill:text-is("Connected")').waitFor();
      assert.match(await loft.innerText(), /0 of 6 slots/);
      assert.match(await page.locator('.machine').first().innerText(), /^This computer\s+\d+ running$/);
      await leave();
      await click('#newGoal');
      const agents = page.locator('#runnerRows .runnerRow');
      const there = agents.filter({ hasText: 'on loft' });
      const boxes = there.locator('input[type=checkbox]');
      await there.locator('.away:text("needs a folder in a Git repository")').first().waitFor();
      assert.deepEqual(
        (await there.locator('label').allInnerTexts()).map((t) => t.split(' on ')[0].trim()),
        ['Codex', 'Claude Code · default', 'Claude Code · work'],
      );
      assert.ok(await boxes.first().isDisabled());
      await page.fill('#goalFolder', 'client');
      await page.waitForFunction(() => !document.querySelector('#runnerRows [data-machine=loft]').disabled);
      await page.check('#goalWrite');
      await page.uncheck('#goalIsolate');
      assert.ok(await boxes.first().isDisabled());
      assert.match(await there.first().innerText(), /needs an own copy for each task/);
      await page.check('#goalIsolate');
      for (const box of await agents.locator('input[type=checkbox]').all()) await box.uncheck();
      await boxes.nth(2).check();
      await page.fill('#goalName', 'Work in the loft ' + width);
      await page.uncheck('#goalReview');
      await page.check('#startTasks');
      await page.fill('#goalTasks', 'Sweep the floor');
      await there.last().scrollIntoViewIfNeeded();
      await shot('faraway');
      await targets('#goalDialog');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead h1:text("Work in the loft")');
      const remote = new URL(page.url()).hash.split('/').at(-1);
      await finished(1);
      assert.match(await row(1).textContent(), /Claude Code on loft/);
      await click('#activityTab');
      await page.waitForSelector('#sideList :text("Sweep the floor on loft")');
      await tasksTab();
      await click('#runsToggle');
      assert.match(await page.innerText('#goalHead'), /Claude Code · work on loft/);
      await page.evaluate(
        (id) => window.eval('goalAction')('add-task', { id, title: 'Move the boxes', brief: '[fake:sleep:4]' }),
        remote,
      );
      await row(2).locator('.line:text("Running on loft")').waitFor();
      const down = root + '/ssh-down-loft';
      await until(() => fs.readFileSync(root + '/machines/loft/launches', 'utf8').includes('Move the boxes'));
      fs.writeFileSync(down, '');
      await row(2).locator('.line:text("Lost contact with loft just now. The agent keeps working there.")').waitFor();
      await fitsIn('#goalView');
      await shot('lost');
      await click('.crumb a');
      await hosts();
      await click('#addMachine');
      await page.fill('#machineName', 'barn');
      await click('#saveMachine');
      await loft.locator('.pill:text-is("Offline")').waitFor();
      await page.waitForSelector('#hostsTrouble .pill:text-is("loft offline")');
      assert.match(await loft.innerText(), /(Connection refused|connection was lost) · just now/);
      await page.locator('.machine').filter({ hasText: 'barn' }).locator('.pill:text-is("Connected")').waitFor();
      await fitsIn('#hostsDialog');
      await targets('#hostsDialog');
      await shot('machines');
      await leave();
      fs.unlinkSync(down);
      await click('#goalRows [href="#/goal/' + remote + '"]');
      await finished(2);
      // A new goal begins with what the last one used.
      await click('#newGoal');
      assert.deepEqual(
        await page.$$eval('#runnerRows input', (all) => all.filter((i) => i.checked).map((i) => i.dataset.machine)),
        ['loft'],
      );
      await click('#goalDialog [data-close]');
      await click('.crumb a');
      // Slots, a pause and the end.
      await hosts();
      await loft.locator('[data-do=slots]').click();
      assert.equal(await page.inputValue('#machineSlots'), '6');
      assert.ok(!(await page.locator('#machineName').isVisible()));
      await page.fill('#machineSlots', '2');
      await click('#saveMachine');
      await loft.locator(':text("0 of 2 slots")').waitFor();
      await loft.locator('[data-do=pause-machine]').click();
      await loft.locator('.pill:text-is("Paused")').waitFor();
      await loft.locator('[data-do=resume-machine]').click();
      await loft.locator('.pill:text-is("Connected")').waitFor();
      confirmed.length = 0;
      await page.locator('.machine').filter({ hasText: 'barn' }).locator('[data-do=remove-machine]').click();
      await gone(page.locator('.machine').filter({ hasText: 'barn' }));
      assert.match(confirmed.join(), /^Remove “barn”\? Goals that use only this machine need other agents/);
      await leave();
      await guards();
    }
    // Work that did not land or was not reviewed, edits that are allowed later, and agents in trouble.
    async function guards() {
      const make = (title, briefs, more) =>
        create(
          {
            title: title + ' ' + width,
            brief: '',
            cwd: 'client',
            write: true,
            isolate: true,
            review: false,
            runners: [{ agent: 'Codex', profile: '', model: '' }],
            tasks: briefs.map((brief, i) => ({ title: 'Part ' + (i + 1), brief })),
            ...more,
          },
        );
      const visit = async (id) => {
        await page.goto(process.argv[2] + '/#/goal/' + id);
        await page.waitForSelector('#goalHead h1');
      };
      const settled = (id, ...want) =>
        until(async () => (await api('goal', { id })).tasks.map((t) => t.state).join() === want.join());
      const late = await make('Only look', ['plain'], { write: false, isolate: false });
      const lost = await make('Half done', ['[fake:write:a.txt:a][fake:fail]', '[fake:write:b.txt:b][fake:fail]']);
      const crash = await make('Nobody looked', ['[fake:reviewcrash]'], { review: true });
      const aside = await make('Vendor a library', ['[fake:nest][fake:fail]']);
      const slow = await make('Slow', ['[fake:sleep:60]'], { cwd: '.', write: false, isolate: false });
      await settled(late, 'done');
      await settled(lost, 'failed', 'failed');
      await settled(crash, 'failed', 'cancelled');

      // The dialog offers copies when edits are turned on after the start.
      await visit(late);
      await click('[data-do=settings]');
      assert.ok(!(await page.locator('#goalIsolate').isVisible()));
      await page.check('#goalWrite');
      assert.ok((await page.locator('#goalIsolate').isVisible()) && (await page.isChecked('#goalIsolate')));
      assert.ok(!(await page.locator('#isolateFixed').isVisible()));
      await more();
      assert.ok(!(await page.isChecked('#goalTrust')));
      await page.check('#goalTrust');
      await page.locator('#goalTrust').scrollIntoViewIfNeeded();
      await targets('#goalDialog');
      await shot('later');
      await more();
      assert.match(await page.innerText('#moreLine'), /project’s Claude settings$/);
      await click('#saveGoal');
      await page.waitForSelector('#goalDialog', { state: 'hidden' });
      const { goal } = await api('goal', { id: late });
      assert.deepEqual([goal.write, goal.isolate, goal.trust], [true, true, true]);
      await click('#runsToggle');
      await page.waitForSelector('#goalHead :text("own Claude settings")');
      await click('[data-do=settings]');
      assert.match(await page.innerText('#isolateFixed'), /own copy .* branch tyrant\//);
      await click('#goalDialog [data-close]');

      // Outside of a repository there is nothing to copy.
      await visit(slow);
      await click('[data-do=settings]');
      await page.check('#goalWrite');
      await page.waitForSelector('#copyField', { state: 'hidden' });
      await click('#saveGoal');
      await page.waitForSelector('#goalDialog', { state: 'hidden' });
      const { goal: plain } = await api('goal', { id: slow });
      assert.deepEqual([plain.write, plain.isolate], [true, false]);

      // Both questions say what is lost.
      await visit(lost);
      confirmed.length = 0;
      await row(1).locator('.taskHead').click();
      await row(1).locator('[data-do=cancel]').click();
      await row(1).locator('.dot[aria-label="Cancelled"]').waitFor();
      await click('#goalHead [data-do=done]');
      await page.waitForSelector('#goalHead .pill:text-is("Done")');
      assert.deepEqual(confirmed, [
        'Cancel the task “Part 1”? Work that did not land will be deleted.',
        '1 task has work that did not land. Their branches will be deleted. Mark the goal done anyway?',
      ]);
      assert.match(errors.join(), /^[^,]*status of 400[^,]*$/);
      errors.length = 0;

      // Files that are in no branch are named first, and kept if the human says no.
      await settled(aside, 'failed');
      await visit(aside);
      confirmed.length = 0;
      await row(1).locator('.taskHead').click();
      await row(1).locator('[data-do=cancel]').click();
      await row(1).locator('.dot[aria-label="Cancelled"]').waitFor();
      assert.equal(confirmed.length, 2);
      assert.match(confirmed[1], new RegExp('^These files are in no branch: .*/trees/' + aside + '-1-1.*They will be deleted\\. Go on\\?$'));
      errors.length = 0;

      // Nobody can work on a goal whose machine is paused.
      const loft = [{ agent: 'Codex', profile: '', model: '', machine: 'loft' }];
      await page.evaluate(() => window.eval('goalAction')('update-machine', { name: 'loft', enabled: false }));
      const alone = await make('Paint the loft', ['plain'], { runners: loft });
      await visit(alone);
      await page.waitForSelector('#goalHead .pill:text-is("No agent: loft is paused")');
      await click('.crumb a');
      const stuck = card('stuck', alone);
      await stuck.locator('.cardTitle span:text-is("No agent can work on this goal: loft is paused.")').waitFor();
      await stuck.scrollIntoViewIfNeeded();
      await targets('#command');
      await shot('stuck');
      await stuck.locator('button:text-is("Choose agents")').click();
      await page.waitForSelector('#goalDialog[open] #goalDialogTitle:text-is("Goal settings")');
      assert.equal(await page.inputValue('#goalName'), 'Paint the loft ' + width);
      await page.check('#runnerRows [data-agent=Codex][data-machine=""]');
      await click('#saveGoal');
      await gone(stuck);
      await until(async () => (await api('goal', { id: alone })).goal.finished);
      const empty = await make('Leave the loft', ['plain'], { runners: loft });
      await card('stuck', empty).locator('button:text-is("Mark goal done")').click();
      await gone(card('stuck', empty));
      assert.equal((await api('goal', { id: empty })).goal.state, 'done');
      await page.evaluate(() => window.eval('goalAction')('update-machine', { name: 'loft', enabled: true }));

      await visit(slow);
      const run = root + '/.tyrant/runs/' + slow + '-1-1';
      await until(() => fs.existsSync(run + '/pid'));
      const then = Date.now() / 1000 - 1530;
      for (const name of ['out.jsonl', 'err.txt']) fs.utimesSync(run + '/' + name, then, then);
      await row(1).locator('.line:text("No output for 25m")').waitFor();
      await fitsIn('#goalView');
      await shot('quiet');

      await click('.crumb a');
      const open = card('failed', crash);
      await open.locator('.cardTitle span:text-is("The work could not be reviewed")').waitFor();
      assert.deepEqual(await open.locator('.acts button').allInnerTexts(), [
        'Accept without review',
        'Retry',
        'Open task',
        'Cancel task',
      ]);
      assert.ok(!(await page.locator('#trouble').isVisible()));
      await pretend((v) => ({ ...v, trouble: 'Agents cannot start: No space left on device (os error 28)' }));
      await page.waitForSelector('#trouble:text("No space left on device")');
      await fitsIn('#command');
      await targets('#command');
      await shot('trouble');
      await honest();
      await page.waitForSelector('#trouble', { state: 'hidden' });
      await open.locator('[data-do=accept]').click();
      await gone(open);
      await settled(crash, 'done', 'cancelled');
    }
    // One card for each matter, what goals decide by themselves, and notifications.
    async function attention() {
      await page.addInitScript(() => {
        window.told = [];
        window.away = false;
        document.hasFocus = () => !window.away;
        window.Notification = class {
          static permission = 'default';
          static async requestPermission() {
            return (Notification.permission = window.answer || 'granted');
          }
          constructor(text, options) {
            window.told.push(text + '|' + options.body);
            window.last = this;
          }
          close() {}
        };
      });
      await page.goto(process.argv[2] + '/#/command');
      const same = card('ask', ids.ask),
        broken = card('failed', ids.failed),
        many = page.locator('#inbox [data-key^="finished-many"]');
      await same.waitFor();
      assert.equal(await page.locator('.card').count(), 3);
      assert.equal(await page.innerText('#needsCount'), '3');
      await same.locator('summary:text("Asked by 12 tasks")').click();
      assert.equal(await same.locator('.members a').count(), 12);
      // It stays open, with the focus, when the card changes.
      const add = (id, title, brief) =>
        page.evaluate((t) => window.eval('goalAction')('add-task', t), { id, title, brief });
      await add(ids.ask, 'One more page', '[fake:ask]');
      await same.locator('summary:text("Asked by 13 tasks")').waitFor();
      assert.ok(await same.locator('.members a').last().isVisible());
      assert.equal(await page.evaluate(() => document.activeElement.textContent), 'Asked by 13 tasks');
      assert.match(await broken.innerText(), /6 tasks failed the same way/);
      assert.match(await many.innerText(), /7 goals are finished/);
      await many.locator('.assumed:text("2 assumptions to check")').waitFor();
      await fitsIn('#command');
      await targets('#command');
      await targets('#topbar');
      const size = page.viewportSize();
      await page.setViewportSize({ width, height: width === 390 ? 1500 : 1000 });
      await shot('attention');
      await page.setViewportSize(size);

      // A link opens its task.
      await same.locator('.members a:text-is("#7")').click();
      await row(7).locator('.taskBody h4').first().waitFor();
      await page.goBack();
      await same.waitFor();

      // The bell: refused, then allowed. Nothing for what was there before or is being looked at.
      const bell = page.locator('#bell');
      await page.evaluate(() => (window.answer = 'denied'));
      await bell.click();
      await page.waitForSelector('#bell[title*="blocked"][aria-pressed=false]', { state: 'attached' });
      await page.evaluate(() => ((Notification.permission = 'default'), (window.answer = 'granted')));
      await bell.click();
      await page.waitForSelector('#bell[aria-pressed=true]', { state: 'attached' });
      const told = () => page.evaluate(() => window.told);
      await add(ended[0], 'Seen at once', '[fake:ask:Are you there?]');
      await card('ask', ended[0]).waitFor();
      await page.evaluate(() => (window.away = true));
      await add(ended[1], 'Look away', '[fake:ask:' + 'Long '.repeat(40) + ']');
      await card('ask', ended[1]).waitFor();
      const since = Date.now();

      // Meanwhile: one answer for all, and one retry.
      assert.deepEqual(await told(), []);
      confirmed.length = 0;
      await same.locator('.option').first().click();
      await gone(same);
      await until(async () => (await api('goal', { id: ids.ask })).tasks.every((t) => t.state === 'done'));
      const { notes } = await api('goal', { id: ids.ask });
      assert.equal(notes.filter((n) => n.text.startsWith('Decision:')).length, 1);
      await broken.locator('[data-do=retry]:text("Retry all 6")').click();
      await gone(broken);
      assert.ok((await api('goal', { id: ids.failed })).tasks.every((t) => t.state === 'todo'));
      assert.deepEqual(confirmed, []);
      await until(async () => (await told()).length);
      assert.ok(Date.now() - since < 14000);
      const [first] = await told();
      assert.match(first, /^(Long ){23}Long….*\|Small fix 1$/);

      // Several at once are one notification, also while the sessions are shown.
      await click('#modes [href="#/sessions"]');
      await page.waitForSelector('#library', { state: 'visible' });
      for (const i of [2, 3]) await add(ended[i], 'Together', '[fake:ask:Now what?]');
      await until(async () => (await told()).length > 1);
      assert.equal((await told())[1], '2 new decisions|');
      await page.evaluate(() => window.last.onclick());
      await at('#/command');
      await page.evaluate(() => (window.away = false));
      await page.reload();
      await page.waitForSelector('#bell[aria-pressed=false]', { state: 'attached' });
      assert.equal(await page.evaluate(() => localStorage.tyrantNotify), 'on');

      // What a goal decided by itself.
      await many.locator('.assumed').click();
      await page.waitForSelector('#assumptionsTab[aria-selected=true]:text("Assumptions 2")');
      await gone(page.locator('#goalHead .assumed'));
      // A new one while another tab is open. The same link leads back.
      await click('#activityTab');
      assert.equal(new URL(page.url()).hash, '#/goal/' + ids.alone);
      await add(ids.alone, 'Name the shop', '[fake:ask:Which name?]');
      await page.locator('#goalHead .assumed:text-is("1 assumption to check")').click();
      await page.waitForSelector('#assumptionsTab[aria-selected=true]:text("Assumptions 3")');
      await gone(page.locator('#goalHead .assumed'));
      for (let i = 0; i < 2; i++) {
        await page.locator('#sideList a:text-is("#2")').click();
        await page.waitForSelector('[data-open="2"][aria-expanded=true]');
        await row(2).locator('.taskHead').click();
        await page.waitForSelector('[data-open="2"][aria-expanded=false]');
        await click('#assumptionsTab');
      }
      await click('#runsToggle');
      assert.match(await page.innerText('#goalHead'), /decides by itself, at most 200 tasks/);
      assert.match(await page.innerText('#sideList'), /is about the region eu/);
      await fitsIn('#goalView');
      await targets('#goalView');
      await page.locator('#goalTabs').scrollIntoViewIfNeeded();
      await shot('assumptions');
      await page.focus('#assumptionsTab');
      await page.keyboard.press('ArrowRight');
      await page.waitForSelector('#groupTabs [aria-selected=true]:focus');
      await page.keyboard.press('ArrowRight');
      await page.waitForSelector('#activityTab[aria-selected=true]:focus');
      await page.waitForSelector('#sideList :text("The agent decides by itself: Which region?")');
      await page.keyboard.press('ArrowLeft');
      await page.keyboard.press('ArrowLeft');
      await page.locator('#sideList li').filter({ hasText: 'docs ' + width + ' 1 is' }).locator('[data-do=correct]').click();
      assert.match(await page.inputValue('#taskName'), /^Correct: Translate the docs \d+ 1 is about the region eu$/);
      assert.match(await page.inputValue('#taskBrief'), /^Task 1 was done on this assumption: Translate/);
      await targets('#taskDialog');
      await shot('correct');
      await page.fill('#taskRule', 'The region is always us');
      await click('#saveTask');
      await finished(4);
      await click('#notesTab');
      await page.waitForSelector('#sideList :text("Decision: The region is always us")');
      await click('#goalHead [data-do=add-task]');
      assert.ok(!(await page.locator('#ruleField').isVisible()));
      assert.equal(await page.inputValue('#taskName'), '');
      await click('#taskDialog [data-close]');

      // The three ways to work while the human is away.
      await click('#goalHead [data-do=settings]');
      assert.equal(await page.inputValue('#goalMode'), 'decide');
      assert.equal(await page.locator('#goalMode option').count(), 3);
      await page.selectOption('#goalMode', 'start');
      await page.fill('#goalBudget', '40');
      await page.locator('#awayField').scrollIntoViewIfNeeded();
      await targets('#goalDialog');
      await shot('away');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead :text("starts work by itself, at most 40 tasks")');
      const { goal } = await api('goal', { id: ids.alone });
      assert.deepEqual([goal.mode, goal.budget], ['start', 40]);
      await click('#newGoal');
      assert.equal(await page.inputValue('#goalMode'), 'ask');
      assert.ok(!(await page.locator('#budgetField').isVisible()));
      assert.match(await page.innerText('#planText'), /and I approve them$/);
      await page.selectOption('#goalMode', 'decide');
      assert.match(await page.innerText('#planText'), /and they start at once$/);
      await page.fill('#goalName', 'Grow ' + width);
      await page.fill('#goalBudget', '5');
      await page.uncheck('#goalReview');
      await page.check('#startTasks');
      await page.fill('#goalTasks', 'Seed');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead h1:text("Grow")');
      const grow = new URL(page.url()).hash.split('/').at(-1);
      await finished(1);
      await add(grow, 'Branch', '[fake:grow]');
      await finished(5);
      await click('.crumb a');
      const limit = card('budget', grow);
      assert.match(await limit.innerText(), /reached its limit of 5 tasks/);
      await limit.scrollIntoViewIfNeeded();
      await shot('budget');
      await limit.locator('[data-do=more-tasks]').click();
      await gone(limit);
      assert.equal((await api('goal', { id: grow })).goal.budget, 105);

      // Finished goals are put away together.
      await page.evaluate(
        async (all) => {
          const act = window.eval('goalAction');
          for (const id of all) await act('cancel', { id, n: 2 });
        },
        ended.slice(0, 4),
      );
      await many.locator('.cardTitle span:text("8 goals are finished")').waitFor();
      await many.locator('[data-do=finish]').click();
      await gone(many);
      await page.waitForSelector('#goalRows .foot a:text(" done")');
    }
    // One instruction for many items, long lists of tasks, rules and the scorecard.
    async function each() {
      await page.goto(process.argv[2] + '/#/command');
      await click('#openScores');
      const scores = page.locator('#scoreRows tr');
      await scores.first().waitFor();
      assert.deepEqual(
        await scores.first().locator('td').allInnerTexts(),
        ['Claude Code · claude-opus-5', '99', '89%', '9 min', 'Rejected in review (7)'],
      );
      assert.match(await scores.last().innerText(), /too few/);
      await fitsIn('#scoresDialog');
      await targets('#scoresDialog');
      await shot('scores');
      await click('#scoresDialog [data-close]');

      // From a pattern to three agents.
      await click('#newGoal');
      assert.ok(!(await page.locator('#eachFields').isVisible()) && !(await page.locator('#eachLine').isVisible()));
      await page.fill('#goalName', 'Type the shop ' + width);
      await page.fill('#goalFolder', 'shop');
      await page.uncheck('#goalReview');
      await page.check('#startEach');
      await page.fill('#goalEach', 'Add type hints to {item}\nChange nothing else.');
      await page.fill('#goalItems', 'README\n README \n\nsrc/part_00.py');
      assert.equal(await page.innerText('#eachLine'), '2 tasks, 4 agents at once');
      assert.ok(!(await page.locator('#tryField').isVisible()));
      await click('#fillFiles');
      await page.fill('#filesPattern', 'lib/*');
      await page.keyboard.press('Enter');
      await page.waitForSelector('#filesNote:text-is("No file matches")');
      const part = 'This folder is too large to search all of it, so files may be missing.';
      await page.route('**/api/files', (route) => route.fulfill({ json: { files: [], more: true, text: part } }));
      await click('#addFiles');
      await page.waitForSelector('#filesNote:text-is("No file matches. ' + part + '")');
      await page.unroute('**/api/files');
      await page.fill('#filesPattern', 'src/**/*.py');
      await click('#addFiles');
      await page.waitForSelector('#filesNote:text-is("59 files added. 1 file with an unusual name was left out.")');
      assert.ok(await page.isChecked('#tryFirst'));
      assert.equal(
        await page.innerText('#eachLine'),
        '61 tasks, 4 agents at once. The first 3 start now, the others when you say so.',
      );
      await page.uncheck('#tryFirst');
      assert.equal(await page.innerText('#eachLine'), '61 tasks, 4 agents at once');
      await page.check('#tryFirst');
      await fitsIn('#goalDialog');
      await targets('#goalDialog');
      await page.locator('#eachFields').scrollIntoViewIfNeeded();
      await shot('each');
      const task = await page.inputValue('#goalEach');
      await page.fill('#goalEach', '');
      await click('#saveGoal');
      assert.match(await page.innerText('#goalError'), /task for each item/);
      await page.fill('#goalEach', task);
      confirmed.length = 0;
      await click('#saveGoal');
      await page.waitForSelector('#goalHead h1:text("Type the shop")');
      assert.deepEqual(confirmed, ['Start 3 of 61 agent runs? They use your plans’ limits. The others wait for you.']);
      const id = new URL(page.url()).hash.split('/').at(-1);
      const rest = page.locator('.taskGroup[data-key=proposed]');
      await rest.locator('[data-do=continue]').waitFor();
      assert.match(await page.innerText('#groupTabs [aria-selected=true]'), /^The other items\s+58$/);
      assert.equal(await rest.locator('[data-do=approve-plan], [data-do=reject-plan]').count(), 0);
      await fitsIn('#goalView');
      await targets('#goalView');
      // One of many.
      await page.fill('#taskFilter', 'part_42 waiting');
      await page.waitForSelector('#taskShown:text-is("0 of 61")');
      await page.fill('#taskFilter', 'PART_42 proposed');
      await page.waitForSelector('#taskShown:text-is("1 of 61")');
      assert.match(await page.locator('.task').innerText(), /src\/part_42\.py/);
      await page.fill('#taskFilter', '');
      await rest.locator('[data-fold=proposed]:text-is("Show all 58")').click();
      await page.waitForFunction(() => document.querySelectorAll('[data-key=proposed] .task').length === 58);
      await shot('goaleach');

      // The card, another instruction, and the rest.
      await click('.crumb a');
      const card3 = card('tried', id);
      assert.match(await card3.innerText(), /3 of 61 tried\. Continue with the other 58\?/);
      assert.match(await card3.locator('li').first().innerText(), /#1 Add type hints to README\s+Finished: Add type hints to README/);
      assert.deepEqual(await card3.locator('.acts button').allInnerTexts(), ['Continue', 'Change the instruction', 'Stop']);
      await fitsIn('#command');
      await targets('#command');
      await card3.scrollIntoViewIfNeeded();
      await shot('tried');
      await card3.locator('[data-do=instruction]').click();
      await page.waitForSelector('#eachDialog[open]');
      assert.equal(await page.inputValue('#eachTask'), 'Add type hints to {item}\nChange nothing else.');
      await targets('#eachDialog');
      await shot('instruction');
      await page.fill('#eachTask', 'Check the types of {item}');
      await click('#saveEach');
      await gone(card3);
      await until(async () => (await api('goal', { id })).goal.counts.done === 61);
      const named = async (n) => (await api('task', { id, n })).task.title;
      assert.deepEqual([await named(3), await named(4)].map((t) => t.split(' src')[0]), ['Add type hints to', 'Check the types of']);

      // A long list is shown in pages, and a link leads to any task.
      await page.goto(process.argv[2] + '/#/goal/' + ids.long);
      await click('[data-fold=done]:text-is("Show all 450")');
      const pager = page.locator('[data-key=done] .pager');
      await pager.locator(':text-is("1–200 of 450")').waitFor();
      assert.equal(await page.locator('.task').count(), 200);
      assert.ok(await pager.locator('button').first().isDisabled());
      for (const next of ['201–400', '401–450']) {
        await pager.locator('button:text-is("Next")').click();
        await pager.locator(':text-is("' + next + ' of 450")').waitFor();
      }
      await page.waitForFunction(() => document.querySelectorAll('.task').length === 50);
      assert.equal(await page.locator('.task').first().getAttribute('data-key'), '50');
      await page.waitForTimeout(2500);
      assert.equal(await page.locator('.task').count(), 50);
      await targets('#goalView');
      // A group of a long goal is chosen by its tab.
      await page.goto(process.argv[2] + '/#/goal/' + ids.long + '/7');
      await row(7).locator('.taskBody :text("Read.")').waitFor();
      await click('#goalHead [data-do=duplicate]');
      await page.waitForSelector('#goalDialog[open]');
      assert.ok(await page.isChecked('#startEach'));
      assert.equal(await page.inputValue('#goalEach'), 'Read {item}');
      assert.equal((await page.inputValue('#goalItems')).split('\n').length, 450);
      await click('#goalDialog [data-close]');

      // An answer that is remembered, on a card and in a goal.
      await click('.crumb a');
      const ask = card('ask', ids.first);
      assert.equal(await ask.locator('.remember').innerText(), 'Remember for all goals in shop');
      // Only what a rule can hold whole can be remembered.
      await ask.locator('.remember input').check();
      await ask.locator('.answer input').fill('x'.repeat(2001));
      assert.ok(await ask.locator('.remember input').isDisabled());
      assert.match(await ask.locator('.remember').innerText(), /more than 2,000 characters cannot be remembered/);
      await ask.locator('.answer input').fill('');
      assert.ok(!(await ask.locator('.remember input').isChecked()));
      await ask.locator('.remember input').check();
      await page.waitForTimeout(2200);
      assert.ok(await ask.locator('.remember input').isChecked());
      await ask.locator('.option').first().click();
      await gone(ask);
      await click('#goalRows [href="#/goal/' + ids.second + '"]');
      await row(1).locator('.taskHead').click();
      await row(1).locator('.remember').waitFor();
      await targets('#goalView');
      await row(1).locator('.remember input').check();
      await row(1).locator('.answer input').fill('pounds');
      await page.keyboard.press('Enter');
      await finished(1);
      await click('.crumb a');
      await click('#openRules');
      const rules = page.locator('#ruleRows li');
      await rules.first().waitFor();
      assert.equal(await rules.count(), 1);
      assert.match(await rules.innerText(), /Which currency should the prices have\? → pounds\s+In .*\/workspace\/shop · since \d* ?\w+/);
      await page.fill('#ruleText', 'Write plain words');
      await click('#saveRule');
      await page.waitForFunction(() => document.querySelectorAll('#ruleRows li').length === 2);
      assert.match(await rules.first().innerText(), /^Write plain words\s+Everywhere/);
      await page.fill('#ruleText', 'Never');
      await page.fill('#ruleFolder', '/');
      await click('#saveRule');
      await page.waitForSelector('#ruleError:text("within the configured workspace")');
      assert.match(errors.join(), /^[^,]*status of 400[^,]*$/);
      errors.length = 0;
      await rules.first().locator('[data-do=edit]').click();
      assert.equal(await page.inputValue('#ruleText'), 'Write plain words');
      await page.fill('#ruleText', 'Write plain words, without exclamation marks');
      await click('#saveRule');
      await rules.first().locator(':text-is("Write plain words, without exclamation marks")').waitFor();
      // An answer has two fields.
      await rules.last().locator('[data-do=edit]').click();
      assert.ok(!(await page.locator('#ruleText').isVisible()));
      assert.equal(await page.inputValue('#ruleQuestion'), 'Which currency should the prices have?');
      assert.equal(await page.inputValue('#ruleAnswer'), 'pounds');
      await page.fill('#ruleAnswer', 'pounds, never pence');
      await fitsIn('#rulesDialog');
      await shot('ruleanswer');
      await click('#saveRule');
      await rules.last().locator(':text-is("Which currency should the prices have? → pounds, never pence")').waitFor();
      assert.ok(await page.locator('#ruleText').isVisible());
      await rules.last().locator('[data-do=pause]').click();
      await rules.last().locator('small:text("Paused")').waitFor();
      await fitsIn('#rulesDialog');
      await targets('#rulesDialog');
      await shot('rules');
      confirmed.length = 0;
      await rules.last().locator('[data-do=delete]').click();
      await page.waitForFunction(() => document.querySelectorAll('#ruleRows li').length === 1);
      assert.match(confirmed.join(), /^Delete the rule “Which currency/);
      await click('#rulesDialog [data-close]');
    }
    // Better instructions for saved agents.
    async function better() {
      const of = (name) => page.locator('#inbox article').filter({ hasText: '“' + name + '” could work better' });
      await page.goto(process.argv[2] + '/#/command');
      const claims = of('Check claims'),
        cause = of('Find the cause');
      await claims.waitFor();
      assert.match(await claims.innerText(), /Its tasks keep failing the first time\. It guessed/);
      assert.equal(await claims.locator('del').innerText(), 'Look at the source.');
      assert.equal(await claims.locator('ins').innerText(), 'Look at the source, and say where.');
      assert.match(await claims.locator('.rewrite').innerText(), /\nNever guess\.$/);
      await fitsIn('#inbox');
      await targets('#inbox');
      await shot('better');
      await claims.locator('[data-do=use-draft]').click();
      await gone(claims);
      await cause.locator('[data-do=edit-draft]').click();
      await page.waitForSelector('#libraryDialog[open]');
      assert.equal(await page.inputValue('#savedName'), 'Find the cause');
      assert.equal(await page.inputValue('#savedHow'), 'Look at the source, and say where.\nNever guess.');
      await page.fill('#savedHow', 'Look twice.');
      await click('#saveSaved');
      const row = page.locator('#savedRows li').filter({ hasText: 'Find the cause' });
      await row.locator('small:text("before the last change 0 of 3")').waitFor();
      await fitsIn('#libraryDialog');
      await targets('#libraryDialog');
      await shot('betterrows');
      confirmed.length = 0;
      await row.locator('[data-do=back]').click();
      await until(async () => !(await row.locator('[data-do=back]').count()));
      assert.match(confirmed.join(), /^Return “Find the cause” to its instructions/);
      await row.locator('[data-do=edit]').click();
      assert.equal(await page.inputValue('#savedHow'), 'Look at the source.\nNever guess.');
      await click('#libraryDialog [data-close]');
      await gone(cause);
    }
    // Goals that are kept alive.
    async function living() {

      const pill = (id) => page.locator('#goalRows [href="#/goal/' + id + '"] .pill').first();
      await page.goto(process.argv[2] + '/#/command');
      await pill(ids.good).waitFor();
      assert.deepEqual(
        [await pill(ids.good).innerText(), await pill(ids.bad).innerText(), await pill(ids.merge).innerText()],
        ['All aims met', 'Needs you', 'Ready to merge'],
      );
      const stuck = card('watch', ids.bad);
      assert.match(await stuck.innerText(), /Not there after 1 try[\s\S]*Exit 22\. curl: \(22\)/);
      assert.equal(await card('finished', ids.good).count(), 0);
      await fitsIn('#inbox');
      await targets('#inbox');
      assert.match(await card('finished', ids.merge).innerText(), /1 file changed[\s\S]*Ready to merge[\s\S]*Merge into main/);
      await shot('keptinbox');
      await page.goto(process.argv[2] + '/#/goal/' + ids.bad);
      await page.waitForSelector('#goalHead :text("Tested every hour")');
      await fitsIn('#goalView');
      await targets('#goalView');
      await shot('keptgoal');
      await click('.crumb a');
      await stuck.locator('[data-do=look]').click();
      await gone(stuck);

      // The merge brings the next look, and then the goal holds.
      await page.goto(process.argv[2] + '/#/goal/' + ids.merge);
      await page.waitForSelector('#goalHead :text("next once you merged")');
      await click('#goalHead [data-do=merge]');
      await page.waitForSelector('#goalHead .pill:text("All aims met")');
      await page.waitForSelector('#goalHead :text-matches("Tested every 15 minutes · last .* · next in [0-9]+m")');

      // A new one from the form, which then changes, and ends.
      await click('.crumb a');
      await click('#newGoal');
      assert.ok(!(await page.locator('#repeatTask').isVisible()) && !(await page.locator('#startNone').isVisible()));
      await page.fill('#goalName', 'Docs match the code ' + width);
      await page.fill('#goalFolder', folder);
      await page.selectOption('#doneKind', 'never');
      assert.match(await page.innerText('#doneField'), /What the agent does each time/);
      assert.ok(await page.isChecked('#startNone'));
      await click('#saveGoal');
      await page.waitForSelector('#goalError:text("Enter what the agent does")');
      await page.selectOption('#doneKind', 'aims');
      assert.match(await page.innerText('#doneField'), /Without an aim, you say when it is done/);
      await page.selectOption('.aimBy', 'command');
      await page.fill('.aimCommand', 'test -f app/line.txt');
      assert.match(await page.innerText('#doneField'), /first the commands, which cost nothing/);
      await page.selectOption('#doneEvery', '1440');
      await page.check('#startNone');
      await page.locator('#doneField').scrollIntoViewIfNeeded();
      await fitsIn('#goalDialog');
      await targets('#goalDialog');
      await shot('keptform');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead h1:text("Docs match the code")');
      await page.waitForSelector('#goalHead .pill:text("All aims met")');
      await shot('keptnew');
      await click('#goalHead [data-do=settings]');
      assert.deepEqual(
        [await page.inputValue('#doneKind'), await page.inputValue('#doneEvery'), await page.inputValue('.aimCommand')],
        ['aims', '1440', 'test -f app/line.txt'],
      );
      await page.selectOption('#doneEvery', '60');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead :text("Tested every hour")');
      await click('#goalHead [data-do=look]');
      await page.waitForSelector('#goalHead .pill:text("All aims met")');
      await click('#goalHead [data-do=settings]');
      await click('.aimGone');
      await click('#saveGoal');
      await page.locator('#goalHead :text("Tested every")').waitFor({ state: 'detached' });
    }
    // A vision, the goals that lead there, and what only the human can judge.
    async function envisioned() {
      await page.goto(process.argv[2] + '/#/command');
      // The vision comes first, with its goals and what agents suggest for it.
      const vision = page.locator('#goalRows .vision');
      await vision.waitFor();
      assert.equal(await page.locator('#goalRows > *').count(), 1);
      assert.match(await vision.locator('h2').innerText(), /^A shop that people love \d+\s+1 of 3 aims met$/);
      assert.equal(await vision.locator('.goalRow').count(), 2);
      assert.equal(await vision.locator('.foot a').innerText(), '1 done');
      const found = vision.locator('.suggestion');
      assert.match(await found.innerText(), /^Make sell\.txt\s+The vision needs/);
      assert.ok(!/Done when/.test(await found.innerText()));
      await found.locator('.what').click();
      assert.match(await found.innerText(), /Done when[\s\S]*test -f sell\.txt[\s\S]*wants to edit files/);
      assert.equal(await page.evaluate(() => document.activeElement.className), 'what');
      const taste = card('taste', ids.taste);
      assert.match(await taste.innerText(), /Your judgment[\s\S]*The colours are calm[\s\S]*The icons fit together/);
      assert.ok(!/contrast/.test(await taste.innerText()));
      await fitsIn('#inbox');
      await targets('#inbox');
      await fitsIn('#goals');
      await targets('#goals');
      await shot('vision');
      await found.locator('.what').click();
      assert.equal(await page.locator('#needsJump').isVisible(), width <= 920);
      if (width <= 920) {
        await click('#needsJump');
        assert.ok(await page.evaluate(() => document.activeElement.matches('.card')));
      }
      // Labels choose goals, and keep the vision above them. What does not fit at first is one click away.
      await pretend((v) => ({ ...v, goals: [...v.goals, ...Array.from({ length: 12 }, (_, i) => ({ ...v.goals.find((g) => g.id === ids.taste), labels: [], id: 'more' + i, title: 'More ' + i }))] }));
      await page.locator('[data-all]:text-is("Show all 14")').waitFor();
      assert.equal(await vision.locator('.goalRow').count(), 8);
      await page.fill('#goalFilter', 'speed');
      await until(async () => (await vision.locator('.goalRow').count()) === 1);
      assert.ok(!(await found.count()));
      await page.waitForSelector('#goalShown:text-is("1 of 14 goals")');
      await page.fill('#goalFilter', 'people love');
      await until(async () => (await vision.locator('.goalRow').count()) === 14);
      await page.fill('#goalFilter', '');
      await allGoals();
      assert.equal(await vision.locator('.goalRow').count(), 14);
      await honest();
      // A goal by hand, from the vision itself.
      await vision.locator('[data-add]').click();
      assert.equal(await page.inputValue('#goalVision'), ids.vision);
      assert.equal(await page.evaluate(() => document.activeElement.id), 'goalName');
      assert.match(await page.inputValue('#goalFolder'), new RegExp('/' + folder + '$'));
      await click('#goalDialog [data-close]');

      await taste.locator('[data-do=short]').click();
      await page.waitForSelector('#toast:has-text("Say what is missing first")');
      await taste.locator('input').first().fill('Less red');
      await taste.locator('[data-do=confirm]').click();
      await page.waitForSelector('#toast:has-text("You wrote what is missing")');
      await shot('taste');
      await taste.locator('[data-do=short]').click();
      await gone(taste);
      await taste.waitFor();
      // The icons were fine, so only the colours are asked about again.
      assert.equal(await taste.locator('input').count(), 1);
      await page.goto(process.argv[2] + '/#/goal/' + ids.taste);
      await page.waitForSelector('#goalHead .aims .met:has-text("The icons fit together")');
      await fitsIn('#goalView');
      await targets('#goalView');
      await shot('aims');
      await click('#goalHead [data-do=confirm]');
      await page.waitForSelector('#goalHead .pill:text("All aims met")');
      await click('.crumb [data-key=vision]');

      await page.waitForSelector('#leadingRows h3 > span:text("speed")');
      assert.match(await page.innerText('#goalHead .stats'), /^Vision\s/);
      assert.deepEqual(await page.locator('#leadingRows h3 > span').allInnerTexts(), ['first use', 'speed', 'Suggested by agents', 'Done']);
      assert.equal(await page.locator('#leadingRows .suggestion').count(), 1);
      await fitsIn('#goalView');
      await targets('#goalView');
      // The title stands over both columns.
      if (width > 860) {
        const wide = (sel) => page.$eval(sel, (el) => el.getBoundingClientRect().width);
        assert.ok((await wide('.goalTop')) > 1.5 * (await wide('#leading')));
      }
      await shot('visionpage');
      // The folder is where it says so, and what was suggested moves along.
      await click('#goalHead [data-do=folder]');
      assert.equal(await page.evaluate(() => document.activeElement.id), 'goalFolder');
      await page.fill('#goalFolder', 'nowhere');
      await click('#saveGoal');
      await page.waitForSelector('#goalError:text("Working directory does not exist")');
      errors.length = 0;
      await page.fill('#goalFolder', folder + '/app');
      await shot('folder');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead [data-do=folder]:text-is("' + folder + '/app")');
      const moved = (await api('overview')).suggested.find((i) => i.vision === ids.vision);
      assert.match(moved.cwd, new RegExp('/' + folder + '/app$'));
      await api('goal', { id: ids.vision }).then(({ goal }) => assert.equal(goal.rooted, false));
      await click('#addGoal');
      assert.equal(await page.inputValue('#goalVision'), ids.vision);
      await page.fill('#goalName', 'Sell abroad ' + width);
      await page.fill('#goalLabels', 'reach, first use');
      await page.fill('.aimText', 'Prices are in euros');
      assert.equal(await page.inputValue('#doneEvery'), '0');
      await click('#addAim');
      await page.locator('.aimText').nth(1).fill('The prices look trustworthy');
      await page.locator('.aimBy').nth(1).selectOption('taste');
      await page.locator('#doneField').scrollIntoViewIfNeeded();
      await fitsIn('#goalDialog');
      await targets('#goalDialog');
      await shot('aimsform');
      await click('#goalDialog [data-close]');

      await click('.crumb a');
      await click('#newVision');
      assert.ok(!(await page.locator('#goalWrite').isVisible()) && !(await page.locator('#startField').isVisible()));
      await page.fill('#goalName', 'Everyone understands it ' + width);
      await page.fill('#goalFolder', folder);
      await click('#saveGoal');
      await page.waitForSelector('#goalError:text("Add at least one aim")');
      await page.fill('.aimText', 'The guide exists [fake:needs:app/line.txt]');
      await page.locator('#goalName').scrollIntoViewIfNeeded();
      await fitsIn('#goalDialog');
      await shot('visionform');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead h1:text("Everyone understands it")');
      await page.waitForSelector('#goalHead .pill:text("All aims met")');
      await click('#goalHead [data-do=settings]');
      assert.equal(await page.innerText('#goalDialogTitle'), 'Vision settings');
      await click('#goalDialog [data-close]');
    }
    // The library of saved agents, and a goal whose tasks are done by one of them.
    async function library() {
      await page.goto(process.argv[2] + '/#/command');
      await click('#openLibrary');
      const rows = page.locator('#savedRows li');
      await page.waitForSelector('#noSaved :text("No saved agents yet.")');
      await click('#addStarters');
      await page.waitForFunction(() => document.querySelectorAll('#savedRows li').length === 5);
      assert.ok(!(await page.locator('#noSaved').isVisible()));
      assert.match(await rows.first().innerText(), /^Check claims\s+Making sure .* true\s+Any provider · read-only/);
      await fitsIn('#libraryDialog');
      await targets('#libraryDialog');
      await shot('library');
      await click('#addSaved');
      assert.ok(await page.locator('#savedModel').isDisabled());
      await page.fill('#savedName', 'check CLAIMS');
      await page.fill('#savedGood', 'Comparing two things');
      await page.fill('#savedHow', 'Put both next to each other.\nName each difference.');
      await page.selectOption('#savedAgent', 'Claude Code');
      await page.fill('#savedModel', 'opus');
      await fitsIn('#libraryDialog');
      await targets('#libraryDialog');
      await shot('savedform');
      await click('#saveSaved');
      await page.waitForSelector('#savedError:text("already in the library")');
      assert.match(errors.join(), /^[^,]*status of 400[^,]*$/);
      errors.length = 0;
      await page.fill('#savedName', 'Compare');
      await click('#saveSaved');
      const compare = rows.filter({ hasText: 'Compare' });
      await compare.locator('small:text("Claude Code, opus · read-only")').waitFor();
      await compare.locator('[data-do=edit]').click();
      assert.equal(await page.inputValue('#savedHow'), 'Put both next to each other.\nName each difference.');
      await click('#cancelSaved');
      assert.ok(!(await page.locator('#savedForm').isVisible()));
      await click('#libraryDialog [data-close]');

      // Only those that the chosen providers can be.
      await click('#newGoal');
      assert.ok(!(await page.locator('#goalWho').isVisible()));
      await page.fill('#goalName', 'Two texts ' + width);
      await page.check('#startTasks');
      await page.fill('#goalTasks', 'Old and new');
      await page.uncheck('#goalReview');
      const names = () => page.$$eval('#goalWho option', (all) => all.map((o) => o.value));
      await until(async () => (await names()).includes('Compare'));
      for (const box of await page.locator('#runnerRows input[data-agent="Claude Code"]').all()) await box.uncheck();
      assert.deepEqual(await names(), ['', 'Check claims', 'Cover with tests', 'Find the cause', 'Make it smaller', 'Write for readers']);
      await page.locator('#runnerRows input[data-agent="Claude Code"]').first().check();
      await page.selectOption('#goalWho', 'Compare');
      // One account per provider: another one replaces the first.
      const claude = page.locator('#runnerRows input[data-agent="Claude Code"]');
      assert.equal(await claude.count(), 2);
      await claude.nth(1).check();
      assert.deepEqual([await claude.nth(0).isChecked(), await claude.nth(1).isChecked()], [false, true]);
      assert.ok(await page.locator('#accountHelp').isVisible());
      assert.equal(await page.inputValue('#goalWho'), 'Compare');
      await fitsIn('#goalDialog');
      await page.locator('#goalWho').scrollIntoViewIfNeeded();
      await shot('doneby');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead h1:text("Two texts")');
      await finished(1);
      assert.match(await row(1).textContent(), /Compare/);
      await click('#goalHead [data-do=add-task]');
      await page.fill('#taskName', 'And the newest');
      await until(async () => (await page.$$eval('#taskWho option', (all) => all.length)) === 7);
      await page.selectOption('#taskWho', 'Check claims');
      await fitsIn('#taskDialog');
      await click('#saveTask');
      await finished(2);
      assert.match(await row(2).textContent(), /Check claims/);
      await fitsIn('#goalView');
      await shot('savedtasks');
      await click('.crumb a');
      await click('#openLibrary');
      await compare.locator('small:text("1 of 1 task passed first time")').waitFor();
      confirmed.length = 0;
      await compare.locator('[data-do=delete]').click();
      await page.waitForFunction(() => document.querySelectorAll('#savedRows li').length === 5);
      assert.match(confirmed.join(), /^Delete “Compare”\?$/);
      await click('#libraryDialog [data-close]');

      // A session can start as one of them.
      await page.goto(process.argv[2] + '/#/sessions');
      await click('#new');
      await until(() => page.locator('#launchWho').isVisible());
      await page.selectOption('#launchWho', 'Cover with tests');
      assert.ok(await page.isChecked('#write'));
      await fitsIn('#launcher');
      await shot('launchas');
      let sent = '';
      await page.route('**/api/action', (route) => {
        sent = JSON.parse(route.request().postData()).prompt;
        return route.fulfill({ status: 400, json: { error: 'Not in this test' } });
      });
      await page.fill('#task', 'The parser');
      await click('#start');
      await page.waitForSelector('#launchError:text("Not in this test")');
      assert.match(sent, /^The parser\n\nWork like this:\nFind what would break/);
      errors.length = 0;
    }
    // The same page on the human's own phone: how to get there, and a decision made from there.
    async function phone() {
      const http = require('node:http');
      const at = 'https://mac.tail1.ts.net/';
      const tailscale = (state) => {
        if (state === 'absent') return fs.rmSync(root + '/tailscale', { force: true });
        fs.copyFileSync(root + '/tailscale-' + state, root + '/tailscale.new');
        fs.renameSync(root + '/tailscale.new', root + '/tailscale');
      };
      await page.goto(process.argv[2] + '/#/command');
      tailscale('absent');
      await click('#openPhone');
      const status = page.locator('#phoneStatus');
      for (const [state, text, code] of [
        ['absent', 'Install Tailscale', []],
        ['stopped', 'Turn on Tailscale on this computer', []],
        ['idle', 'Run this once', ['tailscale serve --bg --https=8443 ' + port]],
        ['raw', 'lets nobody in', ['tailscale serve reset']],
        ['funnel', 'reachable from the internet', [at, 'tailscale funnel reset']],
        ['served', 'open this address', [at]],
      ]) {
        tailscale(state);
        await click('#phoneAgain');
        await until(async () => (await status.innerText()).includes(text) && (await status.locator('code').allInnerTexts()).join() === code.join());
        await fitsIn('#phoneDialog');
        await targets('#phoneDialog');
      }
      await shot('phone');
      await click('#phoneDialog [data-close]');
      // What Tailscale Serve does with a request of its owner.
      await page.route(at + '**', async (route) => {
        const asked = route.request();
        const headers = { ...(await asked.allHeaders()), host: 'mac.tail1.ts.net', 'tailscale-user-login': 'me@example.com' };
        for (const k of Object.keys(headers)) if (k[0] === ':' || k === 'accept-encoding') delete headers[k];
        const body = asked.postData() || '';
        if (body) headers['content-length'] = Buffer.byteLength(body);
        const got = await new Promise((done, fail) => {
          const to = http.request({ host: '127.0.0.1', port, method: asked.method(), path: new URL(asked.url()).pathname, headers }, (r) => {
            const parts = [];
            r.on('data', (d) => parts.push(d));
            r.on('end', () => done({ status: r.statusCode, headers: r.headers, body: Buffer.concat(parts) }));
          });
          to.on('error', fail);
          to.end(body);
        });
        await route.fulfill(got).catch(() => {});
      });
      await page.goto(at + '#/goal/' + ids.asks);
      await page.waitForSelector('#goalHead h1:text("Pick a region")');
      await fits();
      await page.locator('.task[data-key="1"] button:text("eu")').click();
      await until(async () => (await api('goal', { id: ids.asks })).tasks[0].state !== 'asking');
      await shot('phonegoal');
    }
    // A goal that someone else may read: the dialog with every state of Tailscale, and their page.
    async function share() {
      const tailscale = (state) => {
        if (state === 'absent') return fs.rmSync(root + '/tailscale', { force: true });
        fs.copyFileSync(root + '/tailscale-' + state, root + '/tailscale.new');
        fs.renameSync(root + '/tailscale.new', root + '/tailscale');
      };
      await page.goto(process.argv[2] + '/#/goal/' + ids.shop);
      const dialog = page.locator('#shareDialog');
      const status = page.locator('#shareStatus');
      await click('#goalHead [data-do=share]');
      for (const [state, text, code] of [
        ['absent', 'Turn on Tailscale on this computer.', []],
        ['stopped', 'Turn on Tailscale on this computer.', []],
        ['idle', 'Run:', ['tailscale serve --bg ' + port]],
        ['served', 'Send them this link:', ['https://mac.tail1.ts.net/g/' + ids.shop]],
        ['raw', 'can pretend to be someone else', ['tailscale serve reset', 'tailscale serve --bg ' + port]],
        ['funnel', 'Funnel is on', ['tailscale serve reset', 'https://mac.tail1.ts.net/g/' + ids.shop]],
      ]) {
        await status.locator('#shareAgain:enabled').waitFor();
        tailscale(state);
        await click('#shareAgain');
        await until(async () => {
          const shown = await status.locator('code').allInnerTexts();
          return (await status.innerText()).includes(text) && shown.join() === code.join();
        });
        assert.equal(await status.locator('.warning').count(), ['raw', 'funnel'].includes(state) ? 1 : 0);
        assert.match(await status.innerText(), /needs to be in your Tailscale network[^]*sign in with Google/);
        await fitsIn('#shareDialog');
        await targets('#shareDialog');
      }
      await shot('sharefunnel');
      tailscale('served');
      await click('#shareAgain');
      await gone(status.locator('.warning'));
      // Without --share there is nothing that Tailscale could lead to.
      await page.route('**/api/share-status', async (route) => {
        const response = await route.fetch();
        await route.fulfill({ response, json: { ...(await response.json()), listening: null, served: false, url: null } });
      });
      await click('#shareAgain');
      await status.locator('p:text-is("Start Tyrant with --share 4318.")').waitFor();
      await page.unroute('**/api/share-status');
      await click('#shareAgain');
      await status.locator('p:text-is("Send them this link:")').waitFor();
      await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
      await click('#shareStatus [data-text]');
      await status.locator('button:text-is("Copied")').waitFor();
      const link = await page.evaluate(() => navigator.clipboard.readText());
      assert.equal(link, 'https://mac.tail1.ts.net/g/' + ids.shop);

      assert.ok(await page.locator('#noShares').isVisible());
      assert.ok(!(await page.isChecked('#shareNotes')) && !(await page.isChecked('#shareChanges')));
      await page.fill('#shareLogin', 'alice');
      await click('#saveShare');
      await page.waitForSelector('#shareError:text("Enter an email address")');
      errors.length = 0;
      const invite = async (login, ...boxes) => {
        await page.fill('#shareLogin', login);
        for (const box of boxes) await page.check(box);
        await click('#saveShare');
        await dialog.locator('li').filter({ hasText: login.toLowerCase() }).waitFor();
        await until(async () => (await page.inputValue('#shareLogin')) === '');
      };
      await invite('Alice@Example.com', '#shareNotes', '#shareChanges');
      await invite('bob@example.com');
      const line = (login) => dialog.locator('li').filter({ hasText: login }).innerText();
      assert.match(await line('alice'), /not opened yet · with notes · with code changes/);
      assert.ok(!(await line('bob')).includes('with'));

      // What each of them sees.
      const visitor = async (login, path) => {
        const context = await browser.newContext({
          viewport: page.viewportSize(),
          extraHTTPHeaders: { 'Tailscale-User-Login': login },
        });
        const tab = await context.newPage();
        tab.on('pageerror', (e) => errors.push(e.message));
        tab.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
        tab.setDefaultTimeout(9000);
        await tab.goto('http://127.0.0.1:' + port + path);
        return tab;
      };
      const good = async (tab) => {
        // Only a page that got everything says so.
        await tab.waitForSelector('#connection.ok', { state: 'attached' });
        assert.equal(await tab.locator('#connection.fail').count(), 0);
        const [wide, high] = await tab.evaluate(
          (least) => [
            Math.max(document.documentElement.scrollWidth, document.querySelector('#goalView').scrollWidth),
            [...document.querySelectorAll('button, a')]
              .filter((el) => el.offsetParent && el.getBoundingClientRect().height < least)
              .map((el) => el.outerHTML.slice(0, 120)),
          ],
          width === 390 ? 40 : 32,
        );
        assert.ok(wide <= width, 'scrolls sideways: ' + wide);
        assert.deepEqual(high, []);
      };
      const snap = async (tab, name) => {
        if (process.env.TYRANT_SCREENSHOTS)
          await tab.screenshot({ path: process.env.TYRANT_SCREENSHOTS + '/' + name + width + '.png' });
      };
      const a = await visitor('alice@example.com', '/');
      await a.waitForSelector('.goalRow');
      assert.equal(await a.locator('.goalRow').count(), 1);
      assert.match(await a.innerText('.goalRow'), /Move the shop to one currency\s+2 of 4 done · 1 running\s+Active/);
      assert.equal(
        await a.innerText('footer'),
        'Shared by the owner of this Tyrant. Read-only. You are alice@example.com.',
      );
      await good(a);
      await snap(a, 'visitorlist');
      await a.click('.goalRow');
      await a.waitForSelector('#goalHead h1:text("Move the shop to one currency")');
      assert.equal(await a.title(), 'Move the shop to one currency · Tyrant');
      assert.match(await a.innerText('#goalHead'), /The prices are in …\/app\/prices\.py\./);
      assert.deepEqual(await a.locator('.groupHead h2').allInnerTexts(), ['Running', 'Waiting for the owner', 'Done']);
      await a.click('.taskHead[data-open="1"]');
      await a.waitForSelector('.taskBody :text("Finished: Move the shop to one currency 1")');
      assert.ok((await a.locator('#sideList li').count()) >= 2);
      await good(a);
      await a.evaluate(() => document.querySelector('#goalView').scrollTo(0, 0));
      await snap(a, 'visitor');
      await a.click('.taskHead[data-open="3"]');
      await a.waitForSelector('.taskBody .text p:text("Which currency?")');
      assert.ok(!(await a.locator('#goalBody form, #goalBody input').count()));
      await a.click('#showDiff');
      await a.waitForSelector('#diffText .plus:text("CURRENCY")');
      assert.equal(await a.innerText('#diffStat'), '1 file changed');
      assert.equal(await a.locator('.file').count(), 1);
      await snap(a, 'visitordiff');
      await a.click('#closeDiff');
      const b = await visitor('bob@example.com', '/g/' + ids.shop);
      await b.waitForSelector('#goalHead h1');
      assert.equal(await b.locator('#goalSide, #showDiff').count(), 0);
      await good(b);
      const stranger = await visitor('carol@example.com', '/');
      await stranger.waitForSelector(':text("Nothing is shared with you right now.")');
      assert.deepEqual(errors, []);
      await stranger.goto('http://127.0.0.1:' + port + '/g/' + ids.other);
      assert.match(await stranger.innerText('body'), /^There is nothing here, or it is not shared with you\.$/);

      // The human sees who was here, and takes it back.
      await until(async () => /last opened just now/.test(await line('alice')));
      await fitsIn('#shareDialog');
      await targets('#shareDialog');
      await page.setViewportSize({ width, height: width === 390 ? 1000 : 880 });
      await shot('share');
      await dialog.locator('li').filter({ hasText: 'bob' }).locator('button').click();
      await gone(dialog.locator('li').filter({ hasText: 'bob' }));
      await b.waitForSelector(':text("This goal is no longer shared with you.")');
      await b.close();
      errors.length = 0;
      // It never outlives the goal it is about.
      await page.evaluate((id) => (location.hash = '#/goal/' + id), ids.other);
      await dialog.waitFor({ state: 'hidden' });
      await page.waitForSelector('#goalHead h1:text("Prepare the salary review")');
      await click('#goalHead [data-do=share]');
      assert.ok(await page.isDisabled('#shareChanges'));
      await click('#shareDialog [data-close]');
      await page.evaluate((id) => (location.hash = '#/goal/' + id), ids.shop);
      await page.locator('#goalHead .pill:text-is("Shared with 1")').waitFor();
      await fitsIn('#goalView');
      await targets('#goalHead');
      await shot('sharedgoal');
      await page.goto(process.argv[2] + '/#/command');
      await page.locator('.goalRow').filter({ hasText: 'one currency' }).waitFor();
      await fitsIn('#command');
    }
    // Checked against servers of their own, at the same time as the rest.
    const own = { machines, attention, each, library, kept: living, vision: envisioned, better, share, phone }[process.argv[4]];
    if (own) {
      await own();
      assert.deepEqual(errors, []);
      console.log('Checks of ' + process.argv[4] + ' passed at width ' + width);
      return;
    }

    // Command is the default place when there are goals.
    await page.goto(process.argv[2]);
    await page.waitForSelector('#command .goalRow');
    assert.equal(new URL(page.url()).hash, '');
    await allGoals();
    for (const id of Object.values(ids)) await page.waitForSelector('.goalRow[href="#/goal/' + id + '"]');
    for (const [kind, key] of [
      ['ask', 'ask'],
      ['ask', 'keys'],
      ['plan', 'plan'],
      ['failed', 'failed'],
    ])
      await card(kind, ids[key]).waitFor();
    const many = page.locator('#inbox [data-key^="finished-many"]');
    assert.equal(await many.locator('li').count(), 20);
    assert.match(await many.innerText(), /21 goals are finished[^]*and 1 more/);
    const view = await api('overview');
    assert.ok((await page.title()).startsWith('(' + view.inboxTotal + ') Tyrant'));
    assert.equal(await page.getAttribute('#modes [href="#/command"]', 'aria-current'), 'page');
    assert.ok(!(await page.locator('#search').isVisible()));

    // More than a thousand tasks stay a short page.
    const tasks = view.goals.reduce((n, g) => n + g.total, 0);
    assert.ok(tasks > 1000 && view.goals.length > 20);
    assert.equal(await page.locator('.card').count(), Math.min(50, view.inboxTotal));
    assert.equal(
      await page.locator('.goalRow').count(),
      view.goals.filter((g) => g.vision && g.state !== 'done').length,
    );
    assert.equal(await page.locator('#command :is(.task, .agent, .kid)').count(), 0);
    const nodes = await page.evaluate(() => document.querySelectorAll('#command *').length);
    assert.ok(nodes < 4000, nodes + ' nodes');
    const ms = await page.evaluate(async () => {
      const begin = performance.now();
      await window.eval('api')('overview');
      return performance.now() - begin;
    });
    assert.ok(ms < 300, ms + ' ms');
    console.log(
      `Scale at ${width}: ${tasks} tasks, ${view.goals.length} goals, ${nodes} nodes, overview ${ms.toFixed(1)} ms`,
    );
    await fitsIn('#command');
    await targets('#command');
    await targets('#topbar');
    // Tall enough to show every kind of card.
    const size = page.viewportSize();
    await page.setViewportSize({ width, height: width === 390 ? 2400 : 1500 });
    await shot('command');
    await page.setViewportSize(size);

    // The top says what is wrong with machines and accounts, and the rest is one click away.
    assert.match(await page.textContent('#connection'), /^\d+ running · Claude Code · second at its limit until/);
    await hosts();
    assert.match(await page.innerText('#hostsText'), /^This computer · 3 accounts · \d+ of \d+ agents running$/);
    assert.match(
      await page.innerText('#hostsTrouble'),
      /^Claude Code · second at its limit until (\w{3} )?\d\d:\d\d$/,
    );
    const at22 = await page.evaluate(() => {
      const day = new Date();
      day.setHours(22, 40, 0, 0);
      return window.eval('clock')(day.getTime());
    });
    assert.equal(at22, '22:40');
    await pretend((v) => ({
      ...v,
      accounts: v.accounts.map((a) => ({ ...a, hold: Date.now() + 9e6, usable: false })),
      machines: [{ name: 'attic', state: 'offline', text: 'Gone', agents: [], profiles: [], slots: 4, running: 0 }],
    }));
    await page.waitForSelector('#hostsText:text("2 machines · 3 accounts")');
    await page.waitForSelector('#hostsTrouble .pill:text-is("attic offline")');
    assert.equal(await page.locator('#hostsTrouble .pill').count(), 4);
    assert.match(await page.textContent('#connection'), / · 4 problems$/);
    await fitsIn('#hostsDialog');
    await leave();
    await fits();
    await honest();

    // Many goals: a filter, and the rest on demand.
    const open = view.goals.filter((g) => g.vision && g.state !== 'done').length;
    await page.fill('#goalFilter', ' sCale 1');
    await page.waitForSelector('#goalShown:text-is("11 of ' + open + ' goals")');
    assert.equal(await page.locator('.goalRow').count(), 11);
    await page.fill('#goalFilter', 'nothing like it');
    await page.waitForSelector('#goalShown:text-is("0 of ' + open + ' goals")');
    await page.fill('#goalFilter', '');
    await page.locator('.goalRow').nth(open - 1).waitFor();
    await pretend((v) => {
      const g = v.goals.find((g) => g.vision),
        top = { ...v.goals.find((g) => !g.vision), id: 'top' };
      return { ...v, goals: [top, ...Array.from({ length: 70 }, (_, i) => ({ ...g, vision: 'top', id: 'g' + i, title: 'Goal ' + i }))] };
    });
    await click('[data-all]:text-is("Show all 70")');
    await page.locator('.goalRow').nth(69).waitFor();
    assert.equal(await page.locator('[data-all]').count(), 0);
    await honest();
    await pretend((v) => ({ ...v, goals: v.goals.filter((g) => !g.vision).concat(v.goals.filter((g) => g.vision).slice(0, 12)) }));
    await page.waitForSelector('#goalFind', { state: 'hidden' });
    await honest();
    await page.evaluate(() => window.eval('loadOverview')());

    // What an agent suggests waits in its vision, and nowhere else.
    const long = 'npm run test -- ' + 'x'.repeat(170);
    const fast = await suggest('Speed up the tests ' + width, {
      write: true,
      plan: true,
      check: 'test -d . && echo \u202eko',
      commands: ['npm run lint', long],
    });
    await idea(fast).waitFor();
    assert.equal(await card('goal', fast).count(), 0);
    await idea(fast).locator('.what').click();
    const said = await idea(fast).innerText();
    for (const text of ['Speed up the tests', 'Every test runs', 'In workspace · Codex · An agent plans the work · wants to edit files', 'Claude Code session 7f3a'])
      assert.ok(said.includes(text), said);
    // Everything it would run can be read, whatever it hides.
    const shows = async (box, ...all) => {
      assert.deepEqual(await box.locator('code').allInnerTexts(), all);
      for (const code of await box.locator('code').all())
        assert.ok(await code.evaluate((el) => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight + 1));
    };
    const seen = ['test -d . && echo ⟨U+202E⟩ko', 'npm run lint', long];
    await shows(idea(fast), ...seen);
    assert.equal(await page.locator('.goalRow[href="#/goal/' + fast + '"]').count(), 0);
    await idea(fast).scrollIntoViewIfNeeded();
    await fitsIn('#goals');
    await targets('#goalRows');
    await shot('suggested');
    await idea(fast).locator('.more a').click();
    await page.waitForSelector('#goalHead .pill:text-is("Suggested")');
    assert.equal(await page.locator('#goalHead :is([data-do=paused], [data-do=done])').count(), 0);
    await fitsIn('#goalView');
    await shows(page.locator('#goalHead'), ...seen);
    assert.match(await page.innerText('#goalHead .setup'), /Folder\s+workspace\s/);
    await shot('suggestedgoal');
    confirmed.length = 0;
    await click('#goalHead [data-do=active]:text-is("Start")');
    await gone(page.locator('#goalHead .pill:text-is("Suggested")'));
    assert.equal(confirmed.length, 1);
    for (const text of seen) assert.ok(confirmed[0].includes(text), confirmed[0]);
    // All of it is one click away.
    const runs = page.locator('#runsToggle');
    assert.equal(await page.locator('#goalHead code').count(), 0);
    await runs.click();
    await shows(page.locator('#goalHead'), ...seen);
    await targets('#goalHead');
    await runs.click();
    assert.equal(await page.locator('#goalHead code').count(), 0);
    await finished(1);
    await click('#goalHead [data-do=done]');
    await page.waitForSelector('#goalHead [data-do=active]:text("Reopen")', { state: 'attached' });
    // Read-only is not all that is said where commands may run.
    const look = await suggest('Only look ' + width, { commands: ['make probe'] });
    await page.evaluate(() => window.eval('go')('#/command'));
    await idea(look).locator('.what').click();
    assert.match(await idea(look).innerText(), /Read-only, but may run:\s+make probe[^]*read-only, but may run commands/);
    confirmed.length = 0;
    await idea(look).locator('[data-do=active]').click();
    await gone(idea(look));
    assert.match(confirmed.join(), /make probe/);
    await click('#goalRows [href="#/goal/' + look + '"]');
    await click('#runsToggle');
    await page.waitForSelector('#goalHead :text("read-only, but may run commands")');
    await shows(page.locator('#goalHead'), 'make probe');
    await click('#goalHead [data-do=done]');
    await page.waitForSelector('#goalHead [data-do=active]:text("Reopen")', { state: 'attached' });
    confirmed.length = 0;
    for (const where of ['list', 'page']) {
      const id = await suggest('Not this one');
      await page.evaluate(() => window.eval('go')('#/command'));
      const own = idea(id);
      await own.waitFor();
      if (where === 'list') await own.locator('[data-do=discard]').click();
      else {
        await own.locator('.what').click();
        await own.locator('.more a').click();
        await click('#goalHead [data-do=discard]');
        await at('#/goal/' + view.goals.find((g) => !g.vision).id);
        await page.evaluate(() => window.eval('go')('#/command'));
      }
      await gone(own);
    }
    assert.deepEqual(confirmed, Array(2).fill('Discard the suggested goal “Not this one”?'));

    // A few finished goals have a card each.
    await page.evaluate((ids) => window.eval('goalAction')('finish', { ids }), scale);
    await gone(many);
    await card('finished', ids.finished).waitFor();

    // An account at its limit, and the goal that waits for it until the human says "try now".
    await page.reload();
    await allGoals();
    await hosts();
    const account = page.locator('.account').filter({ hasText: 'second' });
    assert.match(await account.locator('.pill').innerText(), /back in 2h/);
    assert.equal(await page.locator('.account').count(), 3);
    await shot('accounts');
    await leave();
    const waiting = page.locator('#goalRows [href="#/goal/' + waits + '"] .pill');
    assert.equal(await waiting.innerText(), 'Waiting for limits · 2h');
    await waiting.click();
    await page.waitForSelector('#goalHead .pill:text-is("Waiting for limits · 2h")');
    await click('.crumb a');
    await hosts();
    // One that is not installed is at no limit.
    await pretend((v) => ({
      ...v,
      accounts: v.accounts.map((a) => (a.hold ? { ...a, absent: true, reason: 'claude was not found' } : a)),
      goals: v.goals.map((g) => (g.id === waits ? { ...g, waitingWhy: 'claude was not found' } : g)),
    }));
    await account.locator('.pill:text-is("claude was not found")').waitFor();
    assert.match(await account.innerText(), /next try in 2h/);
    await page.waitForSelector('#goalRows .pill:text-is("Waiting: claude was not found")');
    await page.waitForSelector('#hostsTrouble .pill:text-is("claude was not found")', { state: 'attached' });
    await honest();
    await account.locator('[data-do=resume-account]').click();
    await gone(account.locator('.pill'));
    await until(async () => !(await account.locator('button').count()));
    await leave();
    await card('finished', waits).waitFor();
    assert.equal(await page.locator('#hostsTrouble .pill').count(), 0);

    // A list that is cut off says so.
    await page.route('**/api/overview', async (route) => {
      const response = await route.fetch();
      await route.fulfill({ response, json: { ...(await response.json()), inboxTotal: 75 } });
    });
    await page.waitForSelector('#inboxNote :text("of 75")');
    await page.unroute('**/api/overview');

    // Half-typed answers survive updates.
    // What an agent was refused is allowed right there, and it goes on.
    const refused = card('ask', ids.refused);
    await refused.locator('.cardTitle').click();
    assert.match(await refused.locator('.blocked').innerText(), /It was not allowed to run\s+cargo build …[^]*cargo test …[^]*Also for the other goals of “Everything else”/);
    await refused.locator('.blocked').scrollIntoViewIfNeeded();
    await shot('refused');
    await page.evaluate(() => (navigator.clipboard.writeText = async (text) => (window.copied = text)));
    await refused.locator('[data-do=resume]:text("Continue in Claude Code")').click();
    await page.waitForFunction(() => /claude --resume [0-9a-f-]{36}$/.test(window.copied));
    await refused.locator('[data-everywhere]').uncheck();
    await refused.locator('[data-run="cargo fmt"]').uncheck();
    await refused.locator('[data-do=permit]').click();
    await gone(refused);
    await until(async () => (await api('goal', { id: ids.refused })).tasks[0].state === 'done');
    assert.deepEqual((await api('goal', { id: ids.refused })).goal.commands, ['cargo build', 'cargo check', 'cargo test', 'cargo clippy']);
    await api('goal-action', { action: 'state', id: ids.refused, state: 'done', request: crypto.randomUUID() });
    await card('ask', ids.ask).locator('.cardTitle').click();
    await card('ask', ids.ask).locator('.answer input').fill('half an answer');
    await page.evaluate(() => window.eval('loadOverview')());
    assert.equal(await card('ask', ids.ask).locator('.answer input').inputValue(), 'half an answer');
    await card('ask', ids.ask).locator('.answer input').fill('');

    // Answer, approve, retry and close from the inbox.
    await card('ask', ids.ask).locator('.option').first().click();
    await gone(card('ask', ids.ask));
    await until(async () => (await api('goal', { id: ids.ask })).tasks[0].state === 'done');
    await card('failed', ids.failed).locator('[data-do=retry]').click();
    await gone(card('failed', ids.failed));
    assert.equal((await api('goal', { id: ids.failed })).tasks[0].state, 'todo');
    await card('finished', ids.finished).locator('[data-do=done]').click();
    await gone(card('finished', ids.finished));
    await gone(page.locator('#goalRows [href="#/goal/' + ids.finished + '"]'));
    await click('#goalRows .foot a');
    await page.waitForSelector('#leadingRows [href="#/goal/' + ids.finished + '"]');
    await click('.crumb a');
    await card('plan', ids.plan).locator('[data-do=approve-plan]').click();
    await gone(card('plan', ids.plan));

    // The keyboard: J to a card, a digit to choose.
    await page.evaluate(() => document.activeElement.blur());
    await page.keyboard.press('j');
    // It begins with the open card, and the one it moves to opens.
    assert.ok(await page.evaluate(() => document.activeElement.matches('.card.open')));
    for (let i = 0; i < 12; i++) await page.keyboard.press('k');
    assert.ok(await page.evaluate(() => document.activeElement.matches('.card.open:first-child')));
    assert.equal(await page.locator('.card.open').count(), 1);
    await until(async () => {
      const key = await page.evaluate(() => document.activeElement.dataset.key);
      if (key.startsWith('ask:' + ids.keys)) return true;
      await page.keyboard.press('j');
    });
    const place = await page.evaluate(() =>
      [...document.querySelectorAll('.card')].indexOf(document.activeElement),
    );
    await page.keyboard.press('1');
    await gone(card('ask', ids.keys));
    assert.equal(
      await page.evaluate(() =>
        [...document.querySelectorAll('.card')].indexOf(document.activeElement),
      ),
      place,
    );
    await until(async () => (await api('goal', { id: ids.keys })).tasks[0].answer === 'eu');

    // The goal of the answered question, and the approved plan.
    await click('#goalRows [href="#/goal/' + ids.ask + '"]');
    await row(1).locator('.dot[aria-label="Done"]').waitFor();
    assert.match(await row(1).innerText(), /Region: eu/);
    await click('.crumb a');
    await click('#goalRows [href="#/goal/' + ids.plan + '"]');
    await page.waitForFunction(
      () => document.querySelectorAll('[data-key=done] .task').length === 4,
      null,
      { timeout: 20000 },
    );
    await row(2).locator('.taskHead').click();
    await row(2).locator('.taskBody :text("Finished: Step one")').waitFor();
    assert.equal(await row(2).locator('.taskHead').getAttribute('aria-expanded'), 'true');
    await row(3).locator('.taskHead').click();
    assert.equal(await page.locator('.taskHead[aria-expanded=true]').count(), 1);
    await click('#activityTab');
    assert.ok((await page.locator('#sideList li').count()) > 5);
    await click('#notesTab');
    assert.match(await page.innerText('#notesTab'), /Notes 4/);
    assert.match(await page.innerText('#sideList'), /note from Step three/);

    // A goal whose tasks work in their own copies, from the dialog to the merge.
    await click('#newGoal');
    assert.ok(!(await page.locator('#goalIsolate').isVisible()));
    await page.check('#goalWrite');
    assert.ok(await page.isChecked('#goalIsolate'));
    await page.fill('#goalName', 'Handle rate limits ' + width);
    assert.ok(!(await page.locator('#goalCheck').isVisible()));
    assert.equal(
      await page.innerText('#moreLine'),
      '4 agents at once · no check · no allowed commands · default models',
    );
    assert.ok(await page.locator('#moreLine').isVisible());
    await more();
    assert.ok(!(await page.locator('#moreLine').isVisible()));
    await page.fill('#goalCheck', 'test -f app/client.py');
    await page.fill('#goalCommands', 'cargo test\n\n npm run lint ');
    await page.uncheck('#goalReview');
    await page.check('#startTasks');
    await page.fill('#goalTasks', 'Describe the limits\nWait and try again\nTest the retries');
    await page.locator('#goalCommands').scrollIntoViewIfNeeded();
    await shot('isolate');
    await targets('#goalDialog');
    // A field that is folded still says what is wrong with it.
    await page.fill('#goalAgents', '');
    await more();
    await page.waitForSelector('#moreOptions:not([open])', { state: 'attached' });
    await click('#saveGoal');
    await page.waitForSelector('#moreOptions[open]');
    await page.fill('#goalAgents', '5');
    await page.fill('#modelRows input >> nth=0', 'fast');
    await more();
    assert.equal(
      await page.innerText('#moreLine'),
      '5 agents at once · check: test -f app/client.py · 2 allowed commands · fast',
    );
    await more();
    await page.fill('#modelRows input >> nth=0', '');
    await page.selectOption('#goalMode', 'start');
    await page.fill('#goalBudget', '90');
    await click('#saveGoal');
    await page.waitForSelector('#goalError:text("not a Git repository")');
    assert.match(errors.join(), /^[^,]*status of 400[^,]*$/);
    errors.length = 0;
    await page.fill('#goalFolder', 'client');
    await click('#saveGoal');
    await page.waitForSelector('#goalHead h1:text("Handle rate limits")');
    const copy = new URL(page.url()).hash.split('/').at(-1);

    // A goal with tasks in every state.
    await page.goto(process.argv[2] + '/#/goal/' + show);
    await page.waitForSelector('#goalHead h1:text("Show every state")');
    await row(3).locator('.taskHead').click();
    await row(3).locator('[data-do=accept]').waitFor();
    assert.match(await row(5).innerText(), /Waits on #2/);
    await fitsIn('#goalView');
    await targets('#goalView');
    await shot('goal');
    await row(1).locator('.taskHead').click();
    await row(1).locator('.taskBody h4').first().waitFor();
    // Menus: inside the window, open while the page updates, and good for the keyboard.
    for (const [menu, count] of [
      ['#goalHead .menu', 5],
      ['#mainMenu', 6],
      ['#newMenu', 3],
    ]) {
      const button = page.locator(menu + ' > summary');
      await button.scrollIntoViewIfNeeded();
      await button.focus();
      await page.keyboard.press('Enter');
      const body = page.locator(menu + ' .menuBody');
      await body.waitFor();
      assert.ok((await body.locator('button:visible').count()) >= count);
      const box = await body.boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= width, menu + ' is cut off');
      await targets(menu);
      await page.evaluate(() => window.eval('reload')());
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('ArrowUp');
      assert.ok(await body.locator('button:visible').first().evaluate((el) => el === document.activeElement));
      await page.keyboard.press('Escape');
      await body.waitFor({ state: 'hidden' });
      assert.ok(await button.evaluate((el) => el === document.activeElement));
      await button.click();
      await page.mouse.click(2, 300);
      await body.waitFor({ state: 'hidden' });
    }

    // The human goes on with what an agent is doing, and hands it back.
    await row(4).locator('.taskHead').click();
    await row(4).locator('[data-do=terminal]:text("Watch in terminal")').waitFor();
    await page.evaluate(() => (navigator.clipboard.writeText = async (text) => (window.copied = text)));
    await page.evaluate(() => (window.copied = ''));
    await row(4).locator('[data-do=resume]').click();
    await page.waitForFunction(() => window.copied);
    assert.match(await page.evaluate(() => window.copied), new RegExp('^cd \\S+; \\S+ goal take ' + show + ' 4; .*resume [0-9a-f-]{36}$'));
    await page.waitForSelector('#toast:text("the agent stops and you go on")');
    assert.equal((await api('goal', { id: show })).tasks.find((t) => t.n === 4).state, 'running');
    await api('goal-action', { action: 'take', id: show, n: 4, request: crypto.randomUUID() });
    await page.evaluate(() => window.eval('reload')());
    await row(4).locator('[data-do=accept]:text("Use my work")').waitFor();
    assert.equal(await row(4).locator('[data-do=accept]').count(), 1);
    assert.equal(await row(4).locator('.answer, .option').count(), 0);
    await row(4).scrollIntoViewIfNeeded();
    await targets('#goalView');
    await shot('yours');
    await row(4).locator('[data-do=give-back]').click();
    await until(async () => (await api('goal', { id: show })).tasks.find((t) => t.n === 4).state === 'running');

    // A new goal with its own tasks, then its settings and one more task.
    await click('#newGoal');
    assert.ok(await page.isChecked('#goalReview'));
    // What the last goal used is still set, except what belongs to that goal alone.
    assert.deepEqual(
      [await page.inputValue('#goalMode'), await page.inputValue('#goalBudget'), await page.inputValue('#goalCheck')],
      ['start', '90', ''],
    );
    assert.equal(await page.innerText('#moreLine'), '5 agents at once · no allowed commands · default models');
    await until(() => page.$$eval('#folders option', (all) => all.some((o) => o.value.endsWith('/workspace/lately'))));
    await page.selectOption('#goalMode', 'ask');
    await page.fill('#goalName', 'Two steps ' + width);
    await page.fill('#goalBrief', 'Both tasks are done.');
    await page.uncheck('#goalReview');
    await page.locator('#moreOptions').scrollIntoViewIfNeeded();
    await shot('newgoal');
    await targets('#goalDialog');
    const inside = await page.$eval('#goalDialog', (el) => el.scrollWidth <= el.clientWidth);
    assert.ok(inside);
    await page.check('#startTasks');
    await click('#saveGoal');
    assert.match(await page.innerText('#goalError'), /at least one task/);
    await page.fill('#goalTasks', 'First step\n\nSecond step\n');
    await click('#saveGoal');
    await page.waitForSelector('#goalHead h1:text("Two steps ' + width + '")');
    const made = new URL(page.url()).hash.split('/').at(-1);
    await finished(2);
    await click('#goalHead [data-do=settings]');
    await more();
    await page.fill('#goalAgents', '2');
    await click('#saveGoal');
    await click('#runsToggle');
    await page.waitForSelector('#goalHead :text("at most 2 at once")');
    assert.equal((await api('goal', { id: made })).goal.runners.length, 2);
    await click('#goalHead [data-do=add-task]');
    await page.fill('#taskName', 'Third step');
    await page.fill('#taskAfter', '1, two');
    await click('#saveTask');
    assert.match(await page.innerText('#taskError'), /task numbers/);
    await page.fill('#taskAfter', '1, 2');
    await click('#saveTask');
    await page.waitForSelector('#taskDialog', { state: 'hidden' });
    await finished(3);
    await click('#goalHead [data-do=paused]');
    await page.waitForSelector('#goalHead [data-do=active]:text("Resume")');
    await click('#goalHead [data-do=done]');
    await page.waitForSelector('#goalHead [data-do=active]:text("Reopen")', { state: 'attached' });

    // Its tasks are done by now.
    await page.goto(process.argv[2] + '/#/goal/' + copy);
    await page.waitForSelector('#goalHead h1:text("Handle rate limits")');
    await finished(3);
    const { goal: apart } = await api('goal', { id: copy });
    assert.deepEqual(
      [apart.isolate, apart.base, apart.check, apart.commands],
      [true, 'main', 'test -f app/client.py', ['cargo test', 'npm run lint']],
    );
    const total = page.locator('#goalHead [data-do=diff]');
    await page.waitForSelector('#goalHead [data-do=diff]:text("3 files changed · +")');
    await page.waitForSelector('#goalHead .primary:text("Merge into main")');
    await fitsIn('#goalView');
    await targets('#goalView');
    await shot('unmerged');
    // A copy starts from everything the human set, and leaves no draft behind.
    await click('#goalHead [data-do=duplicate]');
    await page.waitForSelector('#goalDialog[open]');
    assert.equal(await page.innerText('#goalDialogTitle'), 'New goal');
    assert.deepEqual(
      [
        ...(await Promise.all(['#goalName', '#goalTasks', '#goalCheck', '#goalCommands', '#goalMode', '#goalBudget', '#goalAgents'].map((id) => page.inputValue(id)))),
        ...(await Promise.all(['#goalWrite', '#goalIsolate', '#goalReview', '#startTasks'].map((id) => page.isChecked(id)))),
      ],
      ['Handle rate limits ' + width, 'Describe the limits\nWait and try again\nTest the retries', 'test -f app/client.py', 'cargo test\nnpm run lint', 'start', '90', '5', true, true, false, true],
    );
    assert.match(await page.inputValue('#goalFolder'), /\/workspace\/client$/);
    await shot('duplicate');
    await click('#goalDialog [data-close]');
    await click('#newGoal');
    assert.equal(await page.inputValue('#goalName'), '');
    await click('#goalDialog [data-close]');
    await click('#goalHead [data-do=settings]');
    assert.match(await page.innerText('#isolateFixed'), /own copy .* branch tyrant\//);
    assert.ok(!(await page.locator('#goalIsolate').isVisible()));
    await click('#goalDialog [data-close]');
    await total.click();
    await page.waitForSelector('#diffText .file');
    assert.equal(await page.locator('#diffText .file[open]').count(), 3);
    assert.equal(await page.innerText('#diffStat'), await total.innerText());
    const lines = page.locator('#diffText .plus');
    assert.ok((await lines.allTextContents()).some((t) => t.startsWith('+Requests over the limit')));
    assert.ok((await page.locator('#diffText .code .minus').first().textContent()).startsWith('-'));
    await fitsIn('#diffText');
    await targets('#diffDialog');
    await shot('diff');
    await click('#diffDialog [data-close]');
    await row(3).locator('.taskHead').click();
    await row(3).locator('[data-do=diff]').click();
    await page.waitForSelector('#diffText .file :text("app/test_client.py")');
    assert.equal(await page.locator('#diffText .file').count(), 1);
    await page.keyboard.press('Escape');
    // Its conversation goes on in any terminal.
    await page.evaluate(() => (navigator.clipboard.writeText = async (text) => (window.copied = text)));
    await page.evaluate(() => (window.copied = ''));
    await row(3).locator('[data-do=resume]').click();
    await page.waitForFunction(() => window.copied);
    assert.match(await page.evaluate(() => window.copied), /^cd \S+\/workspace\/client; (env -u CLAUDE_CONFIG_DIR claude --|CLAUDE_CONFIG_DIR=\S+ claude --|codex )resume [0-9a-f-]{36}$/);
    // What agents write is Markdown, and nothing of it is markup.
    assert.equal(
      await page.evaluate(() => window.eval('rich')('## A\n- **b** `<i>`\n- [x](javascript:1)\n\n|a|b|\n|-|-|\n|1|2|')),
      '<p class="heading h2" role="heading" aria-level="4">A</p><ul><li><b>b</b> <code>&lt;i&gt;</code></li><li>x</li></ul>' +
        '<div class="table" tabindex="0"><table><thead><tr><th>a</th><th>b</th></tr></thead><tbody><tr><td>1</td><td>2</td></tr></tbody></table></div>',
    );
    // The output of a check keeps its form.
    assert.match(
      await page.evaluate(() => window.eval('feedback')('The check failed (exit 1): a\n<b>')),
      /The check failed \(exit 1\)<\/p><pre class="output">a\n&lt;b&gt;<\/pre>/,
    );
    // Markup in a file is text, names are read from every form of header, a long diff is folded.
    const odd = [
      'diff --git a/<b>x</b> b/<b>x</b>',
      'new file mode 100644',
      '--- /dev/null',
      '+++ b/<b>x</b>',
      '@@ -0,0 +1,3 @@',
      '+<img src=x onerror=alert(1)>',
      '+diff --git a/no b/no',
      '+++ b/still text',
      'diff --git a/old name b/new name',
      'similarity index 100%',
      'rename from old name',
      'rename to new name',
      'diff --git a/logo.png b/logo.png',
      'Binary files a/logo.png and b/logo.png differ',
      'diff --git a/long b/long',
      '--- a/long',
      '+++ b/long',
      '@@ -1,2100 +0,0 @@',
      ...Array(2100).fill('-gone'),
    ];
    await page.route('**/api/goal-diff', (route) =>
      route.fulfill({ json: { stat: '', diff: odd.join('\n') + '\n', clipped: false } }),
    );
    await total.click();
    await page.waitForSelector('#diffText .file');
    assert.deepEqual(
      (await page.locator('#diffText .path').allInnerTexts()).map((t) => t.replace(/\s+/g, ' ')),
      ['<b>x</b> new', 'new name renamed from old name', 'logo.png binary', 'long'],
    );
    assert.equal(await page.locator('#diffText .file[open], #diffDialog img').count(), 0);
    await click('#diffText summary');
    await page.locator('#diffText .code .plus').first().waitFor();
    assert.equal(await page.locator('#diffText .code .plus').count(), 3);
    assert.equal(await page.innerText('#diffStat'), '4 files changed · +3 −2100');
    await page.unroute('**/api/goal-diff');
    await click('#diffDialog [data-close]');
    await click('.crumb a');
    await card('finished', copy).locator('.cardTitle span:text("3 files changed · +")').waitFor();
    await card('finished', copy).scrollIntoViewIfNeeded();
    await shot('merge');
    confirmed.length = 0;
    await card('finished', copy).locator('[data-do=merge]').click();
    await gone(card('finished', copy));
    assert.match(confirmed.join(), /^Merge “Handle rate limits \d+” into the branch main in .*client\?$/);
    await click('#goalRows [href="#/goal/' + copy + '"]');
    await page.waitForSelector('#goalHead .pill:text-is("Merged")');
    assert.equal(await page.locator('#goalHead [data-do=merge]').count(), 0);
    await click('#activityTab');
    await page.waitForSelector('#sideList :text("Merged into main.")');

    // The digest after an absence.
    await page.evaluate(() => (localStorage.tyrantSeen = Date.now() - 3600000));
    await page.goto('about:blank');
    await page.goto(process.argv[2] + '/#/command');
    await page.waitForSelector('#digest :text("1 hour ago")');
    assert.match(await page.innerText('#digest'), /tasks finished/);
    await click('#dismiss');
    await page.waitForSelector('#digest', { state: 'hidden' });

    // Sessions: workers have their own view, and the browser's history works.
    await click('#modes [href="#/sessions"]');
    await page.waitForSelector('.agent');
    await page.goBack();
    await page.waitForSelector('#command', { state: 'visible' });
    assert.ok(!(await page.locator('#library').isVisible()));
    await page.goForward();
    await at('#/sessions');
    await page.waitForSelector('#library', { state: 'visible' });
    const listed = await page.$$eval('#list [data-id]', (all) => all.map((el) => el.dataset.id));
    const { sessions } = await api('sessions');
    const working = new Set(sessions.filter((s) => s.goal).map((s) => s.id));
    assert.ok(working.size > 200 && listed.length > 0);
    assert.deepEqual(
      listed.filter((id) => working.has(id)),
      [],
    );
    const openRail = () => click('#filters');
    const closeRail = () => click('#closeRail');
    await openRail();
    await click('#rail [data-view=workers]');
    await closeRail();
    await page.locator('.agent').filter({ hasText: 'Scale' }).first().waitFor();
    assert.equal(await page.locator('.agent').count(), 200);
    await click('[data-more]');
    assert.ok((await page.locator('.agent').count()) > 200);
    await page.locator('.agent').filter({ hasText: 'Scale' }).first().click();
    await page.waitForFunction(() =>
      /^‹ Scale \d+ #\d+$/.test(document.querySelector('.goalLink')?.textContent),
    );
    await fits();
    await click('.goalLink');
    await page.waitForSelector('#goalHead h1:text("Scale")');
    // A Claude Code worker leaves a transcript, which opens from its task.
    const goal = await api('goal', { id: new URL(page.url()).hash.split('/')[2] });
    const claude = goal.tasks.filter((t) => t.runner.agent === 'Claude Code').at(-1);
    await page.goto(process.argv[2] + '/#/goal/' + goal.goal.id + '/' + claude.n);
    await row(claude.n).locator('[data-do=transcript]').click();
    await at('#/sessions');
    await page.waitForFunction(
      (title) => document.querySelector('#top h1')?.textContent === title,
      claude.title,
    );
    await back();
    await openRail();
    await click('#clearFilters');
    await closeRail();
    await gone(page.locator('.agent').filter({ hasText: 'Scale' }).first());

    // The rest is about ordinary sessions. Cmd or Ctrl+K leads there from anywhere.
    await page.goto(process.argv[2] + '/#/command');
    await page.waitForSelector('#command', { state: 'visible' });
    await page.keyboard.press('Control+k');
    assert.equal(await page.evaluate(() => document.activeElement.id), 'query');
    await page.goto('about:blank');
    await page.goto(process.argv[2] + '/#/sessions');
    await page.waitForSelector('.agent');
    await shot('list');
    await fits();
    const child = 'Collect endpoint signatures';
    assert.equal(await page.locator('.agent').filter({ hasText: child }).count(), 0);
    assert.equal(await page.locator('.kid').count(), 0);
    assert.match(await page.innerText('.kids-toggle'), /1 subagent/);
    await click('.kids-toggle');
    assert.equal(await page.locator('.kid').count(), 1);
    await shot('kids');
    await click('.kid');
    assert.match(await page.innerText('#top'), /Subagent of\s+Write API documentation/);
    await page.waitForSelector('.kid.selected', { state: 'attached' });
    await click('#parent');
    assert.equal(await page.innerText('#top h1'), 'Write API documentation');
    await select('webhook');
    await click('#details');
    await page.waitForSelector('#accountBody .quota');
    assert.match(await page.innerText('#accountBody'), /75% left/);
    assert.match(await page.innerText('#accountBody'), /Next reset/);
    assert.match(await page.innerText('#accountBody'), /local@example.test/);
    assert.equal(await page.getAttribute('#details', 'aria-pressed'), 'true');
    await shot('usage');
    await fits();
    await page.keyboard.press('Escape');
    await page.waitForSelector('#usagePanel', { state: 'hidden' });
    assert.equal(await page.getAttribute('#details', 'aria-pressed'), 'false');
    await click('#details');
    await click('#closeUsage');
    await page.waitForSelector('#usagePanel', { state: 'hidden' });
    await click('#organize');
    await page.fill('#rename', 'Fix duplicate webhook delivery');
    await page.fill('#groupName', 'Release 1.4');
    await page.fill('#labels', 'urgent, backend, URGENT');
    await click('#organizeForm button.primary');
    await page.waitForSelector('#organizer', { state: 'hidden' });
    assert.equal(await page.locator('#top .chip').count(), 3);
    await click('#pin');
    await page.waitForTimeout(100);
    await back();
    await openRail();
    await page.selectOption('#by', 'group');
    await closeRail();
    await page.waitForSelector('.group:has-text("Release 1.4")');
    if (width !== 390) await page.waitForSelector('#prompt');
    await shot('app');
    await pickLabel('urgent');
    await page.waitForFunction(() => document.querySelectorAll('.agent').length === 1);
    await pickLabel('urgent');
    await page.waitForFunction(() => document.querySelectorAll('.agent').length > 1);
    await page.fill('#query', 'aubergine');
    await page.waitForSelector('mark', { state: 'attached' });
    await page.fill('#query', '');
    await select('webhook');
    await page.fill('#prompt', 'draft for A');
    await select('offline cache');
    await page.waitForSelector('#prompt');
    assert.equal(await page.inputValue('#prompt'), '');
    await select('webhook');
    await page.waitForSelector('#prompt');
    assert.equal(await page.inputValue('#prompt'), 'draft for A');
    await fits();
    await click('#rex');
    await click('#paneRows button');
    await page.waitForSelector('#screen');
    assert.match(await page.innerText('#screen'), /Test screen/);
    await click('#panes [data-close]');
    if (width === 1360) {
      await click('#new');
      await page.fill('#task', 'test task');
      await click('#start');
      await page.waitForSelector('[data-action=steer]');
      await page.fill('#prompt', 'next');
      await click('[data-action=steer]');
      await page.waitForSelector('[data-action=accept]');
      await click('[data-action=accept]');
      await page.waitForSelector('[data-action=send]');
      // The next approval is given in Command.
      await page.fill('#prompt', 'again');
      await click('[data-action=send]');
      await page.waitForSelector('[data-action=steer]');
      await page.fill('#prompt', 'next');
      await click('[data-action=steer]');
      await click('#modes [href="#/command"]');
      const approval = page.locator('[data-key^="approval:"]');
      await approval.waitFor();
      assert.match(await approval.innerText(), /cargo test/);
      await approval.locator('[data-do=allow]').click();
      await gone(approval);
      await click('#modes [href="#/sessions"]');
      await page.waitForSelector('[data-action=send]');
    }
    await page.reload();
    await page.waitForSelector('.agent');
    await select('webhook');
    await page.waitForSelector('#top .chip:has-text("urgent")');
    // Tyrant is killed and started again while a message is not sent yet.
    fs.writeFileSync(root + '/history', '');
    const { id: kept } = await api('action', {
      action: 'start',
      agent: 'Claude Code',
      profile: '',
      cwd: '.',
      prompt: 'Sort the parcels',
      request: crypto.randomUUID(),
    });
    await page.evaluate(() => window.eval('refresh')());
    await select('Sort the parcels');
    await page.waitForSelector('[data-action=send]');
    await page.fill('#prompt', 'Then the letters');
    await fits();
    await targets('#top');
    await shot('managed');
    const far = (await api('sessions')).sessions.filter((s) => s.machine !== 'Local');
    assert.deepEqual(errors, []);
    // Its transcript is old, but Claude Code says that it is open.
    const sessionId = kept.split(':')[2];
    fs.utimesSync(root + '/.claude/projects/again/' + sessionId + '.jsonl', 1.7e9, 1.7e9);
    fs.writeFileSync(root + '/agents.json', JSON.stringify([{ sessionId, status: 'idle' }]));
    fs.writeFileSync(root + '/restart', '');
    await until(() => !fs.existsSync(root + '/restart'));
    // Another machine may be known before the sessions of this one.
    const early = { sessions: far, scanning: true, warnings: [], root: '/', profiles: [''], peers: {} };
    await page.route('**/api/sessions', (route) => route.fulfill({ json: early }));
    await page.reload();
    await page.waitForSelector('#top h1:text-is("Remote history")', { state: 'attached' });
    await page.unroute('**/api/sessions');
    // Nothing could be loaded in between.
    errors.length = 0;
    if (width !== 1360) await select('Sort the parcels');
    await page.waitForSelector('[data-action=take]');
    assert.match(await page.innerText('#composer'), /^This session may be open in another program\. Close it there first\.\s+Use it here anyway$/);
    await targets('#composer');
    await shot('elsewhere');
    await click('[data-action=take]');
    await page.waitForSelector('[data-action=send]');
    assert.equal(await page.inputValue('#prompt'), 'Then the letters');
    await click('[data-action=send]');
    await page.waitForSelector('.entry:has-text("Claude fixture: Then the letters")');
    await page.waitForSelector('[data-action=send]');
    assert.equal(await page.inputValue('#prompt'), '');
    await click('#forget');
    await page.waitForSelector('#composer:has-text("Transcript only")');
    assert.equal(await page.locator('#forget').count(), 0);
    assert.deepEqual(errors, []);
    console.log('Browser checks passed at width ' + width);
    await page.close();
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
