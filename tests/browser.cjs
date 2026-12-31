/* Run with python3 tests/smoke.py node tests/browser.cjs, with Playwright on NODE_PATH. */
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const seeded = JSON.parse(process.env.TYRANT_GOALS);
(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    for (const width of [1360, 768, 390]) {
      const page = await browser.newPage({ viewport: { width, height: width === 390 ? 844 : 880 } });
      const errors = [];
      page.on('pageerror', (e) => errors.push(e.message));
      page.on('console', (m) => {
        if (m.type() === 'error') errors.push(m.text());
      });
      page.setDefaultTimeout(9000);
      const click = async (sel) => page.locator(sel).first().click();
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
        const sheet = width < 1100;
        if (sheet) await click('#filters');
        await click('#rail [data-label="' + label + '"]');
        if (sheet) {
          assert.ok(await page.locator('#rail').isVisible());
          await click('#closeRail');
          assert.ok(!(await page.locator('#rail').isVisible()));
        }
      };
      // The same requests the page makes.
      const api = (name, data = {}) =>
        page.evaluate(([name, data]) => window.eval('api')(name, data), [name, data]);
      const state = (id, state) =>
        page.evaluate(
          ([id, state]) =>
            window.eval('api')('goal-action', {
              action: 'state',
              id,
              state,
              request: crypto.randomUUID(),
            }),
          [id, state],
        );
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
              .filter((el) => el.offsetParent)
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
      const ids = seeded.sets[width];

      // Command is the default place when there are goals.
      await page.goto(process.argv[2]);
      await page.waitForSelector('#command .goalRow');
      assert.equal(new URL(page.url()).hash, '');
      if (width !== 1360) {
        for (const [key, id] of Object.entries(ids)) await state(id, key === 'failed' ? 'paused' : 'active');
        for (const id of Object.values(ids)) await page.waitForSelector('.goalRow[href="#/goal/' + id + '"]');
      }
      for (const [kind, key] of [
        ['ask', 'ask'],
        ['ask', 'keys'],
        ['plan', 'plan'],
        ['failed', 'failed'],
        ['finished', 'finished'],
      ])
        await card(kind, ids[key]).waitFor();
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
        view.goals.filter((g) => g.state !== 'done').length,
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

      // A list that is cut off says so.
      await page.route('**/api/overview', async (route) => {
        const response = await route.fetch();
        await route.fulfill({ response, json: { ...(await response.json()), inboxTotal: 75 } });
      });
      await page.waitForSelector('#inboxNote :text("of 75 decisions")');
      await page.unroute('**/api/overview');

      // Half-typed answers survive updates.
      await card('ask', ids.ask).locator('input').fill('half an answer');
      await page.evaluate(() => window.eval('loadOverview')());
      assert.equal(await card('ask', ids.ask).locator('input').inputValue(), 'half an answer');
      await card('ask', ids.ask).locator('input').fill('');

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
      await click('#doneToggle');
      await page.waitForSelector('#doneRows [href="#/goal/' + ids.finished + '"]');
      await click('#doneToggle');
      await card('plan', ids.plan).locator('[data-do=approve-plan]').click();
      await gone(card('plan', ids.plan));

      // The keyboard: J to a card, a digit to choose.
      await page.evaluate(() => document.activeElement.blur());
      await page.keyboard.press('j');
      assert.equal(
        await page.evaluate(() =>
          [...document.querySelectorAll('.card')].indexOf(document.activeElement),
        ),
        0,
      );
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
      await row(1).locator('.pill:text-is("Done")').waitFor();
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
      assert.ok((await page.locator('#sideList li').count()) > 5);
      await click('#notesTab');
      assert.match(await page.innerText('#notesTab'), /Shared notes · 4/);
      assert.match(await page.innerText('#sideList'), /note from Step three/);

      // A goal with tasks in every state.
      await page.goto(process.argv[2] + '/#/goal/' + seeded.show);
      await page.waitForSelector('#goalHead h1:text("Show every state")');
      await row(3).locator('.taskHead').click();
      await row(3).locator('[data-do=accept]').waitFor();
      assert.match(await row(5).innerText(), /Waits on #2/);
      await fitsIn('#goalView');
      await targets('#goalView');
      await shot('goal');
      await row(1).locator('.taskHead').click();
      await row(1).locator('.taskBody h4').first().waitFor();

      // A new goal with its own tasks, then its settings and one more task.
      await click('#newGoal');
      assert.ok(await page.isChecked('#goalReview'));
      await page.fill('#goalName', 'Two steps ' + width);
      await page.fill('#goalBrief', 'Both tasks are done.');
      await page.uncheck('#goalReview');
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
      const finished = (count) =>
        page.waitForFunction(
          (count) => document.querySelectorAll('[data-key=done] .task').length === count,
          count,
          { timeout: 20000 },
        );
      await finished(2);
      await click('#goalHead [data-do=settings]');
      await page.fill('#goalAgents', '2');
      await click('#saveGoal');
      await page.waitForSelector('#goalHead :text("of 2 allowed")');
      assert.equal((await api('goal', { id: made })).goal.runners.length, 3);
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
      await page.waitForSelector('#goalHead [data-do=active]:text("Reopen")');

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
      const openRail = async () => width < 1100 && (await click('#filters'));
      const closeRail = async () => width < 1100 && (await click('#closeRail'));
      await openRail();
      await click('#rail [data-view=workers]');
      await closeRail();
      await page.locator('.agent').filter({ hasText: 'Scale' }).first().waitFor();
      assert.equal(await page.locator('.agent').count(), 200);
      await click('[data-more]');
      assert.ok((await page.locator('.agent').count()) > 200);
      await page.locator('.agent').filter({ hasText: 'Scale' }).first().click();
      await page.waitForFunction(() =>
        /^Scale \d+ #\d+$/.test(document.querySelector('.goalLink')?.textContent),
      );
      await fits();
      await click('.goalLink');
      await page.waitForSelector('#goalHead h1:text("Scale")');
      // A Claude Code worker leaves a transcript, which opens from its task.
      const goal = await api('goal', { id: new URL(page.url()).hash.split('/').at(-1) });
      const claude = goal.tasks.filter((t) => t.runner.agent === 'Claude Code').at(-1);
      await click('[data-fold=done]');
      await row(claude.n).locator('.taskHead').click();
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
      await page.selectOption('#by', 'group');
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
      // The next width uses its own goals.
      for (const id of Object.values(ids)) await state(id, 'done');
      assert.deepEqual(errors, []);
      console.log('Browser checks passed at width ' + width);
      await page.close();
    }
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
