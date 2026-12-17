import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import { spawn } from 'node:child_process';

// Music journey against a synthetic Core (API mocked with page.route): albums first, album and artist pages,
// links from the player, shuffle, queue, synchronised lyrics, phone layout, and no player in the administration.
// Run after `npm run build`; it starts `vite preview` itself unless MEDIA_WEB_TEST_URL points at a running server.
const external = process.env.MEDIA_WEB_TEST_URL;
const base = external ?? 'http://127.0.0.1:5190/app';
const launch = process.env.MEDIA_WEB_TEST_CHANNEL ? { channel: process.env.MEDIA_WEB_TEST_CHANNEL } : {};
const report = process.env.MEDIA_MUSIC_REPORT_DIR;
if (report) mkdirSync(report, { recursive: true });

/** A quiet tone: a real, finite file the browser plays without codecs. */
function toneWav(seconds, rate = 8000) {
  const samples = seconds * rate;
  const data = Buffer.alloc(44 + samples * 2);
  data.write('RIFF', 0); data.writeUInt32LE(36 + samples * 2, 4); data.write('WAVE', 8);
  data.write('fmt ', 12); data.writeUInt32LE(16, 16); data.writeUInt16LE(1, 20); data.writeUInt16LE(1, 22);
  data.writeUInt32LE(rate, 24); data.writeUInt32LE(rate * 2, 28); data.writeUInt16LE(2, 32); data.writeUInt16LE(16, 34);
  data.write('data', 36); data.writeUInt32LE(samples * 2, 40);
  for (let i = 0; i < samples; i += 1) data.writeInt16LE(Math.round(Math.sin((i / rate) * 2 * Math.PI * 440) * 800), 44 + i * 2);
  return data;
}
const wav = toneWav(60);

const titles = ['Lueur du matin', 'Les chemins que nous empruntons à travers les paysages de notre enfance', 'Marée basse', 'Contretemps', 'Verre dépoli', 'Dernier métro', 'Sous la pluie fine', 'Horizon'];
const catalogue = [
  ['Aube claire', 'Atelier Nord', 8], ['Nuit blanche', 'Atelier Nord', 5], ['Les grands fonds', 'Atelier Nord', 6],
  ['Cartes postales', 'Camille Orme', 7], ['Intérieur jour', 'Camille Orme', 4], ['Polaroïd', 'Deux Rives', 8],
  ['Rails', 'Deux Rives', 5], ['Compilation d’été', 'Artistes divers', 6], ['Minéral', 'Ensemble Basalte', 4],
  ['Vents contraires', 'Ensemble Basalte', 8], ['Le temps long', 'Iris Vallon', 6], ['Papier plié', 'Iris Vallon', 5],
  ...Array.from({ length: 110 }, (_, i) => [`Volume ${String(i + 1).padStart(3, '0')}`, `Zéphyr ${Math.floor(i / 10)}`, 3])
];
const tracks = catalogue.flatMap(([album, albumArtist, count], a) => Array.from({ length: count }, (_, i) => ({
  id: `t${a}-${i}`, libraryId: 'music', title: titles[i % titles.length], album, albumArtist,
  artist: a === 7 ? `Interprète ${i + 1}` : i === 2 ? `${albumArtist} feat. Lou` : albumArtist,
  trackNumber: a === 0 && i >= 5 ? i - 4 : i + 1, discNumber: a === 0 ? (i >= 5 ? 2 : 1) : null,
  duration: 60, codec: 'pcm_s16le', mime: 'audio/wav', coverUrl: a === 8 ? null : `/api/v1/music/tracks/t${a}-0/cover`
})));
const lyrics = '[00:00.00]Première ligne du matin\n[00:03.00]La lumière rejoint les horizons\n[00:06.00]\n[00:09.00]On avance sans se retourner\n[00:12.00]Les rues se vident, la ville respire\n[00:15.00]Et tout recommence\n[00:18.00]Encore une fois\n[00:21.00]Jusqu’au bout de la nuit\n[00:24.00]Dernière ligne';

function cover(id) {
  const hue = (Number(/^t(\d+)/.exec(id)[1]) * 47) % 360;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="600" height="600"><defs><linearGradient id="g" x2="1" y2="1"><stop stop-color="hsl(${hue} 70% 55%)"/><stop offset="1" stop-color="hsl(${(hue + 70) % 360} 60% 25%)"/></linearGradient></defs><rect width="600" height="600" fill="url(#g)"/><circle cx="${180 + (hue % 240)}" cy="250" r="130" fill="hsl(${(hue + 180) % 360} 70% 75%)" opacity=".85"/><path d="M0 600 L220 330 L420 600Z" fill="#0008"/></svg>`;
}

const matches = (track, p) => {
  const owner = track.albumArtist || track.artist;
  const q = p.get('q')?.toLowerCase();
  return (!p.get('album') || track.album === p.get('album')) && (!p.get('artist') || owner === p.get('artist'))
    && (!q || `${track.title} ${track.artist} ${track.album} ${track.albumArtist}`.toLowerCase().includes(q));
};
function group(list, key, make) {
  const groups = new Map();
  for (const track of list) { const k = key(track); groups.set(k, [...(groups.get(k) ?? []), track]); }
  return [...groups.values()].map(make);
}
const requests = [];
async function api(route) {
  const url = new URL(route.request().url());
  const path = url.pathname;
  const p = url.searchParams;
  const paged = items => {
    requests.push(path + url.search);
    const offset = Number(p.get('offset') ?? 0);
    const limit = Number(p.get('limit') ?? 100);
    return { items: items.slice(offset, offset + limit), total: items.length, offset, limit };
  };
  if (path.endsWith('/content')) {
    const start = Number(/bytes=(\d+)-/.exec(route.request().headers().range ?? '')?.[1] ?? 0);
    return route.fulfill({ status: 206, contentType: 'audio/wav', body: wav.subarray(start), headers: { 'accept-ranges': 'bytes', 'content-range': `bytes ${start}-${wav.length - 1}/${wav.length}` } });
  }
  if (path.endsWith('/cover')) return route.fulfill({ contentType: 'image/svg+xml', body: cover(path.split('/').at(-2)) });
  let json = { items: [], total: 0, sessions: [], extensions: [], groups: [], users: [], libraries: [], nodes: [], roots: [], localRoots: [], scans: [], lists: [], invites: [], devices: [] };
  if (path.endsWith('/auth/me')) json = { user: { id: 'u', login: 'test', role: 'administrator' }, csrfToken: 'synthetic' };
  else if (path.endsWith('/preferences')) json = { locale: 'fr', theme: globalThis.theme ?? 'dark' };
  else if (path.endsWith('/server')) json = { serverName: 'Aether', welcomeMessage: '' };
  else if (/\/admin\/(tasks\/(schedules|system)|artwork\/jobs)$/.test(path)) json = [];
  else if (path === '/api/v1/libraries') json = { libraries: [{ id: 'films', name: 'Films', kind: 'films' }, { id: 'music', name: 'Musique', kind: 'music' }] };
  else if (path === '/api/v1/lists') json = { lists: [{ id: 'mix', name: 'Ma sélection', owned: true, visibility: 'private' }] };
  else if (path.endsWith('/lyrics')) json = path.includes('/t3-') ? { text: '', source: 'unavailable' } : { text: lyrics, source: 'library' };
  else if (path === '/api/v1/music') json = paged(tracks.filter(track => matches(track, p)));
  else if (path === '/api/v1/music/albums') json = paged(group(tracks.filter(track => matches(track, p)), t => `${t.albumArtist}\0${t.album}`, g => ({ album: g[0].album, albumArtist: g[0].albumArtist, trackCount: g.length, totalDuration: 60 * g.length, coverUrl: g[0].coverUrl })));
  else if (path === '/api/v1/music/artists') json = paged(group(tracks.filter(track => matches(track, p)), t => t.albumArtist, g => ({ artist: g[0].albumArtist, albumCount: new Set(g.map(t => t.album)).size, trackCount: g.length, coverUrl: g[0].coverUrl })));
  return route.fulfill({ json });
}

async function preview() {
  if (external) return null;
  const server = spawn('npx', ['vite', 'preview', '--port', '5190', '--strictPort', '--host', '127.0.0.1'], { stdio: 'ignore' });
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try { if ((await fetch(`${base}/`)).ok) return server; } catch { /* not listening yet */ }
    await new Promise(resolve => setTimeout(resolve, 200));
  }
  server.kill();
  throw new Error('vite preview did not start');
}

const server = await preview();
const browser = await chromium.launch({ headless: true, args: ['--autoplay-policy=no-user-gesture-required'], ...launch });
async function open(options = {}) {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block', locale: 'fr-FR', ...options });
  const page = await context.newPage();
  page.setDefaultTimeout(10_000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (message.type() === 'error' && !/^(Failed to load resource|WebSocket connection)/.test(message.text())) errors.push(message.text()); });
  await page.route('**/api/v1/**', api);
  const shot = async name => { if (report) { await page.waitForTimeout(700); await page.screenshot({ path: `${report}/${name}.png` }); } };
  const button = (name, scope = page) => scope.getByRole('button', { name, exact: true });
  const heading = (name, scope = page) => scope.getByRole('heading', { name, exact: true });
  const playing = () => page.waitForFunction(() => { const audio = document.querySelector('audio'); return audio && !audio.paused && audio.currentTime > 0.1; });
  const current = title => page.waitForFunction(title => document.querySelector('.music-player .copy strong')?.textContent === title, title);
  const fits = async () => assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, 'no horizontal overflow');
  return { context, page, errors, shot, button, heading, playing, current, fits };
}

try {
  {
    const { context, page, errors, shot, button, heading, playing, current, fits } = await open();
    const bar = page.locator('.music-player');

    // Albums come first, and the rest of the library loads while scrolling.
    await page.goto(`${base}/music/`);
    await page.getByRole('link', { name: 'Ouvrir l’album Aube claire', exact: true }).waitFor();
    assert.equal(await page.getByRole('link', { name: 'Albums', exact: true }).getAttribute('aria-current'), 'page');
    assert.equal(await page.locator('.covers li').count(), 100);
    await fits(); await shot('albums');
    await page.mouse.wheel(0, 20_000);
    await page.waitForFunction(() => document.querySelectorAll('.covers li').length === 122);
    const last = page.getByRole('link', { name: 'Ouvrir l’album Volume 110', exact: true });
    await last.scrollIntoViewIfNeeded();
    const scrolled = await page.evaluate(() => scrollY);
    assert(scrolled > 1000);
    await last.click();
    await heading('Volume 110').waitFor();
    assert.equal(await page.evaluate(() => scrollY), 0, 'an album opens at its top');
    await page.goBack();
    await last.waitFor();
    await page.waitForFunction(expected => Math.abs(scrollY - expected) < 50, scrolled);

    // Album page: discs, featured artist, play, then the links of the playing title.
    await page.evaluate(() => scrollTo(0, 0));
    await page.getByRole('link', { name: 'Ouvrir l’album Aube claire', exact: true }).click();
    await heading('Aube claire').waitFor();
    assert.equal(await page.locator('.track').count(), 8);
    assert.deepEqual(await page.locator('.disc').allInnerTexts(), ['Disque 1', 'Disque 2']);
    await heading('Autres albums de Atelier Nord').waitFor();
    await shot('album');
    await button('Lecture').click();
    await playing(); await current('Lueur du matin');
    await fits(); await shot('album-playing');
    await bar.getByRole('link', { name: 'Atelier Nord', exact: true }).click();
    await heading('Atelier Nord').waitFor();
    assert.equal(await page.locator('.covers li').count(), 3);
    await page.waitForFunction(() => document.querySelectorAll('.track').length === 19);
    await fits(); await shot('artist');
    await bar.getByRole('link', { name: 'Aube claire', exact: true }).click();
    await heading('Aube claire').waitFor();
    await page.getByRole('link', { name: 'Atelier Nord feat. Lou', exact: true }).click();
    await heading('Atelier Nord').waitFor();

    // All tracks: every row leads to its artist and album.
    await page.goto(`${base}/music/?view=tracks`);
    await page.locator('.track').first().waitFor();
    await shot('tracks');
    const row = page.locator('.track').nth(13);
    await row.getByRole('link', { name: 'Les grands fonds', exact: true }).last().click();
    await heading('Les grands fonds').waitFor();

    // Compilation: the performer owns no album but still has a page.
    await page.goto(`${base}/music/?album=${encodeURIComponent('Compilation d’été')}&artist=Artistes+divers`);
    await page.getByRole('link', { name: 'Interprète 2', exact: true }).click();
    await heading('Interprète 2').waitFor();
    assert.equal(await page.locator('.track').count(), 1);

    // Search gathers artists, albums and tracks; Back leaves it in one step.
    await page.goto(`${base}/music/`);
    await page.getByRole('searchbox', { name: 'Rechercher un titre, artiste ou album' }).pressSequentially('camille', { delay: 60 });
    await heading('Artistes').waitFor(); await heading('Morceaux').waitFor();
    assert.equal(await page.locator('.track').count(), 11);
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('type')), 'search');
    await shot('search');
    await page.getByRole('searchbox').fill('introuvable');
    await heading('Aucun résultat').waitFor();
    await page.getByRole('searchbox').fill('');
    await page.waitForFunction(() => !location.search);

    // Cover button, track menu, queue.
    await page.locator('.cover').first().hover();
    await button('Lire Aube claire').click();
    await playing(); await current('Lueur du matin');
    await page.getByRole('link', { name: 'Ouvrir l’album Rails', exact: true }).click();
    await heading('Rails').waitFor();
    await page.getByLabel('Options pour Contretemps', { exact: true }).click();
    await page.getByText('Ajouter à une playlist', { exact: true }).click();
    await button('Ma sélection').waitFor();
    await shot('menu');
    await button('Lire ensuite').click();
    await bar.getByRole('button', { name: 'File d’attente', exact: true }).click();
    const queue = page.getByRole('dialog', { name: 'File d’attente', exact: true });
    assert.equal(await queue.locator('.item').count(), 9);
    assert.match(await queue.locator('.item').nth(1).innerText(), /Contretemps/);
    await shot('queue');
    await queue.locator('.item').nth(1).hover();
    await button('Retirer Contretemps de la file', queue).first().click();
    assert.equal(await queue.locator('.item').count(), 8);
    await page.keyboard.press('Escape');
    await queue.waitFor({ state: 'detached' });
    const order = () => page.evaluate(() => JSON.parse(localStorage.getItem('aether.music.queue')).tracks.map(track => track.id));
    const before = await order();
    await bar.getByRole('button', { name: 'Lecture aléatoire', exact: true }).click();
    assert.deepEqual([...await order()].sort(), [...before].sort());
    await bar.getByRole('button', { name: 'Lecture aléatoire', exact: true }).click();
    assert.deepEqual(await order(), before, 'turning shuffle off restores the album order');

    // Lyrics follow the voice, and a line jumps to its moment.
    await bar.getByRole('button', { name: 'Paroles', exact: true }).click();
    const player = page.getByRole('dialog', { name: 'Musique en cours', exact: true });
    await button('On avance sans se retourner', player).click();
    await page.waitForFunction(() => { const audio = document.querySelector('audio'); return !audio.paused && audio.currentTime >= 9; });
    await page.waitForFunction(() => document.querySelector('.lyrics .active')?.textContent === 'On avance sans se retourner');
    await page.mouse.move(5, 400);
    await page.waitForFunction(() => { const line = document.querySelector('.lyrics .active').getBoundingClientRect(); return line.top > innerHeight * 0.2 && line.top < innerHeight * 0.55; });
    await shot('lyrics');
    await page.waitForFunction(() => document.querySelector('.lyrics .active')?.textContent.startsWith('Les rues'));
    await button('File d’attente', player).click();
    await shot('player-queue');
    await button('File d’attente', player).click();
    await shot('player');
    await player.getByRole('link', { name: 'Atelier Nord', exact: true }).click();
    await heading('Atelier Nord').waitFor();
    await player.waitFor({ state: 'detached' });
    await button('Lire Aube claire').waitFor({ state: 'detached' });

    // The administration has no music: the bar leaves, the sound stops, and the queue comes back afterwards.
    await playing();
    await page.evaluate(() => history.pushState(null, '', location.href));
    await page.getByRole('button', { name: 'Menu profil', exact: true }).click();
    await page.getByRole('link', { name: /Tableau de bord/ }).first().click();
    await page.waitForURL(/\/admin\//);
    await bar.waitFor({ state: 'detached' });
    assert.equal(await page.locator('audio').evaluate(audio => audio.paused), true);
    assert.equal(await page.evaluate(() => document.body.classList.contains('music-playing')), false);
    await shot('admin');
    await page.goto(`${base}/music/`);
    await bar.waitFor();
    assert.equal(await page.locator('audio').evaluate(audio => audio.paused), true);
    await bar.getByRole('button', { name: 'Arrêter et vider la file', exact: true }).click();
    await bar.waitFor({ state: 'detached' });

    await page.goto(`${base}/music/?album=${encodeURIComponent('Cartes postales')}&artist=Camille+Orme`);
    await button('Lecture').click();
    await bar.getByRole('button', { name: 'Paroles', exact: true }).click();
    await heading('Pas de paroles pour ce morceau').waitFor();
    await shot('no-lyrics');
    assert.deepEqual(errors, []);
    await context.close();
    console.log('PASS desktop');
  }

  for (const [name, viewport] of [['phone', { width: 390, height: 844 }], ['small', { width: 320, height: 640 }], ['tablet', { width: 820, height: 1180 }], ['landscape', { width: 844, height: 390 }]]) {
    const { context, page, errors, shot, button, heading, playing, fits } = await open({ viewport, hasTouch: true, isMobile: true });
    await page.goto(`${base}/music/`);
    await page.locator('.covers li').first().waitFor();
    await fits(); await shot(`${name}-albums`);
    await page.goto(`${base}/music/?view=tracks`);
    await page.locator('.track').first().waitFor();
    await fits(); await shot(`${name}-tracks`);
    await page.goto(`${base}/music/?album=Aube+claire&artist=Atelier+Nord`);
    await heading('Aube claire').waitFor();
    await page.locator('.track').nth(1).tap();
    await playing();
    await fits(); await shot(`${name}-album`);
    const nav = page.locator('.mobile-nav');
    if (await nav.isVisible()) {
      const [player, tabs] = [await page.locator('.music-player').boundingBox(), await nav.boundingBox()];
      assert(player.y + player.height <= tabs.y + 1, 'the player stays above the navigation');
    }
    // A tap anywhere on the title opens the player, not only on the cover.
    await page.locator('.music-player .copy strong').tap({ force: true });
    const player = page.getByRole('dialog', { name: 'Musique en cours', exact: true });
    const inside = async () => { for (const control of [button('Piste suivante', player), button('Paroles', player)]) { const box = await control.boundingBox(); assert(box.x >= 0 && box.y >= 0 && box.x + box.width <= viewport.width + 1 && box.y + box.height <= viewport.height + 1, `${name}: controls on screen ${JSON.stringify(box)}`); } };
    await shot(`${name}-player`); await inside();
    await button('Paroles', player).tap();
    await page.waitForFunction(() => document.querySelector('.lyrics .active'));
    await shot(`${name}-lyrics`); await inside();
    await button('File d’attente', player).tap();
    await shot(`${name}-queue`);
    await button('Réduire le lecteur', player).tap();
    await player.waitFor({ state: 'detached' });
    assert.deepEqual(errors, []);
    await context.close();
    console.log('PASS', name);
  }

  globalThis.theme = 'light';
  const { context, page, shot, button, playing } = await open();
  await page.goto(`${base}/music/?album=Aube+claire&artist=Atelier+Nord`);
  await button('Lecture').click();
  await playing(); await shot('light-album');
  await page.goto(`${base}/music/`);
  await page.locator('.covers li').first().waitFor(); await shot('light-albums');
  await context.close();
  console.log('PASS light theme');
} finally {
  await browser.close();
  server?.kill();
}
