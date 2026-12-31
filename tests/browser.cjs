/* Run with python3 tests/smoke.py node tests/browser.cjs, with Playwright on NODE_PATH. */
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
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
      await page.goto(process.argv[2]);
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
      }
      await page.reload();
      await page.waitForSelector('.agent');
      await select('webhook');
      await page.waitForSelector('#top .chip:has-text("urgent")');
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
