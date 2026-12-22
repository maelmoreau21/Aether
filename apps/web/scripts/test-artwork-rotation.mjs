import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';

// Synthetic API/images: verifies browser rendering and interaction, not provider network access.
const origin = process.env.MEDIA_TEST_ORIGIN ?? 'http://127.0.0.1:5192';
const output = process.env.MEDIA_REPORT_DIR ?? '../../output/playwright/artwork-rotation-ui';
await mkdir(output, { recursive: true });
const browser = await chromium.launch({ channel: 'chrome', headless: true });
/** A WebP drawn by the browser itself: nothing to prepare before the run. */
async function picture(width, height, transparent) {
  const page = await browser.newPage();
  const data = await page.evaluate(([width, height, transparent]) => {
    const canvas = Object.assign(document.createElement('canvas'), { width, height }), draw = canvas.getContext('2d');
    if (!transparent) { const fill = draw.createLinearGradient(0, 0, width, height); fill.addColorStop(0, '#24435c'); fill.addColorStop(1, '#c98a4b'); draw.fillStyle = fill; draw.fillRect(0, 0, width, height); }
    draw.fillStyle = '#ffffff'; draw.fillRect(width / 4, height / 3, width / 2, height / 3);
    return canvas.toDataURL('image/webp').split(',')[1];
  }, [width, height, transparent]);
  await page.close();
  return Buffer.from(data, 'base64');
}
try {
  const raster = await picture(800, 1200, false), transparentLogo = await picture(600, 240, true);
  const context = await browser.newContext({ viewport: { width: 1440, height: 1000 } });
  const page = await context.newPage(); page.setDefaultTimeout(10000);
  const errors = []; page.on('pageerror', error => errors.push(error.message));
  let token = 'synthetic-session-one';
  const images = ['poster', 'backdrop', 'logo', 'thumb', 'illustration'].flatMap(kind => ['a', 'b'].map(suffix => ({ id: `${kind}-${suffix}`, kind, origin: 'provider', provider: 'tmdb', position: 0, language: 'fr', url: `/api/v1/works/film/images/${kind}-${suffix}` })));
  const work = { id: 'film', kind: 'film', title: 'Images renouvelées', year: 2026, description: 'Fixture créée pour ce test.', libraryId: 'films', synthetic: false, editions: [], posterUrl: images[0].url, artwork: { backdrop: images[2].url }, imageVariants: images };
  let savedPreferences = { locale:'fr',theme:'dark',artworkRotation:{enabled:true,languageMode:'interface',rotationMode:'sequential',minHoursBetweenSwitches:0,poolSize:4,preferredLanguage:'fr',fallbackLanguage:'en',includeUnknownLanguage:true,allowAnyLanguageFallback:true} };
  let collected;
  await page.context().route('**/api/v1/**', async route => {
    const request = route.request(); const url = new URL(request.url()); const path = url.pathname;
    if (path.endsWith('/pin')) {
      assert.equal(request.headers()['x-csrf-token'], token);
      const image = images.find(image => path.includes('/' + image.id + '/pin'));
      image.pinned = request.postDataJSON().pinned;
      await route.fulfill({ status: 204 }); return;
    }
    if (/\/works\/film\/images\//.test(path)) {
      await route.fulfill({ contentType: 'image/webp', body: path.includes('/logo-') ? transparentLogo : raster }); return;
    }
    let json = {};
    if (path.endsWith('/auth/me')) json = { user: { id: 'test-admin', login: 'admin', role: 'administrator' }, csrfToken: token };
    else if (path.endsWith('/auth/status')) json = { initialized: true };
    else if (path.endsWith('/preferences')) { if(request.method()==='PUT') savedPreferences={...savedPreferences,...request.postDataJSON()}; json=savedPreferences; }
    else if (path.endsWith('/catalog/film')) json = work;
    else if (path.endsWith('/catalog')) json = { items: url.searchParams.get('kind') === 'series' ? [] : [work], total: 1, offset: 0, limit: 24 };
    else if (path.endsWith('/works/film/images')) json = { images };
    else if (path.endsWith('/extensions/images/collect')) {
      assert.equal(request.headers()['x-csrf-token'], token); collected = request.postDataJSON();
      json = { downloaded: 2, duplicates: 1, skipped: 0, errors: [], partial: true };
    }
    else if (path.endsWith('/libraries')) json = { libraries: [{ id: 'films', name: 'Films', kind: 'films' }] };
    else if (path.endsWith('/progress')) json = { items: [] };
    else if (path.endsWith('/lists')) json = { lists: [] };
    else if (path.includes('/feedback/')) json = { favorite: false, liked: null };
    else if (path.endsWith('/account/sessions')) json = { sessions: [] };
    else if (path.endsWith('/account/avatar/extensions')) json = { extensions: [] };
    else if (path.endsWith('/account/avatar/collections')) json = { packs: [] };
    else if (path.endsWith('/account/avatar')) { await route.fulfill({ status: 404 }); return; }
    else if (path.endsWith('/server')) json = { name: 'Synthetic' };
    await route.fulfill({ json });
  });
  const decoded = async selector => {
    await page.waitForFunction(selector => { const image = document.querySelector(selector); return image?.complete && image.naturalWidth > 0; }, selector, { timeout: 5000 }).catch(async error => { await page.screenshot({ path: `${output}/failure.png`, fullPage: true }); console.log(JSON.stringify({ selector, errors, images: await page.locator('img').evaluateAll(images => images.map(image => ({ cls: image.className, src: image.src, width: image.naturalWidth }))) })); throw error; });
    return page.locator(selector).first().getAttribute('src');
  };
  await page.goto(`${origin}/app/films/?work=film`);
  await page.getByRole('heading', { name: work.title, exact: true }).waitFor();
  const first = await decoded('.poster-image');
  const firstBackdrop = await decoded('img.backdrop');
  const logo = await decoded('.title-logo');
  // The choice holds while the page is open, whatever its size.
  await page.setViewportSize({ width: 900, height: 900 }); await page.setViewportSize({ width: 1440, height: 1000 });
  assert.equal(await decoded('.poster-image'), first);
  // A new visit shows another poster and another scene; the title logo never changes.
  await page.reload();
  const second = await decoded('.poster-image');
  assert.notEqual(second, first);
  assert.notEqual(await decoded('img.backdrop'), firstBackdrop);
  assert.equal(await decoded('.title-logo'), logo);
  token = 'synthetic-session-two'; await page.reload();
  assert.notEqual(await decoded('.poster-image'), second);
  assert.equal(await decoded('.title-logo'), logo);
  await page.getByRole('button', { name: 'Plus d’actions et informations' }).click();
  await page.getByText('Modifier les images', { exact: true }).click();
  const dialog = page.getByRole('dialog', { name: `Modifier les images · ${work.title}` });
  await dialog.locator('.meta', { hasText: /tmdb$/ }).first().waitFor();
  assert.equal(await dialog.locator('.meta[title="fr · tmdb"]').count(), images.length, 'every image names its language and source');
  await dialog.getByRole('button', { name: 'Collecter les images', exact: true }).click();
  await dialog.getByText(/2 images téléchargées · 1 doublon évité/).waitFor({ timeout: 5000 }).catch(async error => { console.log({ collected, errors, dialog: await dialog.innerText().catch(() => 'closed') }); throw error; });
  assert.deepEqual(collected, { workId: 'film' }, 'languages and limits come from the library settings');
  await page.screenshot({ path: `${output}/collection-desktop.png`, fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  await page.screenshot({ path: `${output}/collection-mobile.png`, fullPage: true });
  const currentPoster = await page.locator('.poster-image').getAttribute('src');
  const nextVisit = await page.context().newPage();
  await nextVisit.goto(`${origin}/app/films/?work=film`);
  await nextVisit.waitForFunction(() => { const image = document.querySelector('.poster-image'); return image?.complete && image.naturalWidth > 0; });
  assert.notEqual(await nextVisit.locator('.poster-image').getAttribute('src'), currentPoster, 'new tab must rotate even with the same authentication session');
  await nextVisit.close();
  await page.goto(`${origin}/app/settings/#display`);
  const rotation = page.getByRole('checkbox', { name: 'Activer la rotation automatique' });
  await rotation.uncheck();
  await page.getByLabel('Langue des affiches').selectOption('original');
  const saved = page.waitForResponse(response => response.url().endsWith('/preferences') && response.request().method()==='PUT');
  await page.getByRole('button',{name:'Enregistrer l’affichage',exact:true}).click(); await saved;
  assert.equal(savedPreferences.artworkRotation.enabled,false);
  await page.reload(); await rotation.waitFor(); assert.equal(await rotation.isChecked(),false);
  assert.equal(await page.getByLabel('Langue des affiches').inputValue(),'original');
  token='synthetic-session-three'; await page.reload(); await rotation.waitFor(); assert.equal(await rotation.isChecked(),false);
  assert.deepEqual(errors, []);
  await writeFile(`${output}/result.json`, JSON.stringify({ mockApi: true, browser: browser.version(), decodedRoles: ['poster', 'backdrop', 'logo'], stableDuringVisit: true, nextVisitChanged: true, newVisitWithoutLoginChanged: true, collection: collected, preferencePersistsAfterReloadAndLogin: true, pageErrors: errors }, null, 2));
  console.log('PASS: decoded artwork roles, stability during a visit, changes on the next one, collection CSRF/body/status, saved preferences and mobile overflow. Mock API only.');
} finally { await browser.close(); }
