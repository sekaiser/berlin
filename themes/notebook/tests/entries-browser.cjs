const assert = require('node:assert/strict');
const {contrast} = require('./contrast.cjs');

async function inspectEntries(page, screenshot, width, print, enlarged) {
  const illustrated = page.locator('.journal-entry--illustrated').first();
  const textOnly = page.locator('.journal-entry:not(.journal-entry--illustrated)').first();
  for (const [name, entry] of [['illustrated', illustrated], ['text', textOnly]]) {
    assert.ok(await entry.isVisible());
    assert.equal(await entry.evaluate(el => getComputedStyle(el).backgroundColor), 'rgba(0, 0, 0, 0)');
    const link = entry.locator('.journal-entry-link');
    assert.equal(await link.evaluate(el => getComputedStyle(el).fontWeight), '400');
    const colors = await entry.evaluate(el => [...el.querySelectorAll('h3, .journal-excerpt, .publication-metadata')].map(node => ({
      ink: getComputedStyle(node).color,
      paper: getComputedStyle(document.body).backgroundColor,
    })));
    for (const color of colors) assert.ok(contrast(color.ink, color.paper) >= 4.5);
    assert.ok(await entry.evaluate(el => el.firstElementChild.classList.contains('journal-entry-copy')));
    const image = entry.locator('img');
    if (name === 'illustrated') {
      await image.evaluate(el => el.decode());
      assert.ok(await image.getAttribute('alt'));
      const geometry = await image.evaluate(el => ({
        image: el.getBoundingClientRect(),
        copy: el.closest('.journal-entry').querySelector('.journal-entry-copy').getBoundingClientRect(),
      }));
      assert.ok(width <= 640 ? geometry.copy.bottom <= geometry.image.top : geometry.copy.right < geometry.image.left);
    } else {
      assert.equal(await image.count(), 0);
    }
    await entry.scrollIntoViewIfNeeded();
    await screenshot(`entry-${name}`);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
  const link = illustrated.locator('.journal-entry-link');
  const target = await link.getAttribute('href');
  const home = page.url();
  await link.focus();
  assert.ok(await link.evaluate(el => parseFloat(getComputedStyle(el).outlineWidth) >= 2));
  await page.keyboard.press('Enter');
  await page.waitForURL(target);
  assert.match(await page.locator('h1').innerText(), /Reading a small plot/);
  await page.goto(home);
  if (enlarged) await page.addStyleTag({content:'html { font-size: 200% !important; }'});
  await page.evaluate(() => document.fonts.ready);
  if (print) {
    await page.emulateMedia({media:'print'});
    await illustrated.scrollIntoViewIfNeeded();
    await screenshot('entry-print');
    await page.emulateMedia({media:'screen'});
  }
}

module.exports = {inspectEntries};
