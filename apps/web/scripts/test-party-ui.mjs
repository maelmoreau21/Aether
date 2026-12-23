import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

// "Watch together" seen by a member who does not lead the session: invitation link → waiting room → common start →
// panel → stopped from outside and back → end of the session. The Core and its party socket are synthetic.
// Run after `npm run build`; it starts `vite preview` itself unless MEDIA_WEB_TEST_URL points at a running server.
const external = process.env.MEDIA_WEB_TEST_URL;
const base = external ?? 'http://127.0.0.1:5190/app';
const launch = process.env.MEDIA_WEB_TEST_CHANNEL ? { channel: process.env.MEDIA_WEB_TEST_CHANNEL } : {};

async function sampleVideo() {
  const folder = await mkdtemp(join(tmpdir(), 'aether-party-'));
  try {
    const file = join(folder, 'sample.webm');
    const result = spawnSync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'testsrc=size=320x180:rate=15:duration=60', '-f', 'lavfi', '-i', 'sine=frequency=440:duration=60',
      '-c:v', 'libaom-av1', '-usage', 'realtime', '-cpu-used', '8', '-b:v', '100k', '-g', '15', '-pix_fmt', 'yuv420p', '-c:a', 'libopus', '-y', file], { encoding: 'utf8' });
    assert.equal(result.status, 0, `ffmpeg is needed to make the test film: ${result.error?.message ?? result.stderr}`);
    return await readFile(file);
  } finally { await rm(folder, { recursive: true, force: true }); }
}
const film = await sampleVideo();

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

const member = (userId, displayName, role) => ({ userId, displayName, role, isReady: role === 'host', isBuffering: false, isOnline: true, joinedAt: 1, hasControl: role === 'host' });
const party = {
  id: 'p1', name: 'Soirée', hostUserId: 'ana', hostName: 'Ana', mediaId: 'w1', mediaTitle: 'Alpha', controlMode: 'host_only', state: 'waiting',
  position: 0, positionUpdatedServerMs: Date.now(), isLocked: false, waitForBuffering: true, autoStart: false, createdAt: 1
};

const server = await preview();
const browser = await chromium.launch({ headless: true, ...launch });
try {
  const context = await browser.newContext({ locale: 'fr-FR', viewport: { width: 1280, height: 720 } });
  const page = await context.newPage(); page.setDefaultTimeout(10000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));

  const sent = [];
  let room;
  let seq = 1;
  const say = message => room.send(JSON.stringify(message));
  await page.routeWebSocket('**/api/v1/remote/ws', () => {});
  await page.routeWebSocket('**/api/v1/parties/p1/ws', socket => {
    room = socket;
    socket.onMessage(raw => {
      const message = JSON.parse(String(raw));
      if (message.type === 'ping') say({ type: 'pong', clientEpochMs: message.clientEpochMs, serverEpochMs: Date.now() });
      else sent.push(message);
    });
    say({ type: 'syncState', party, members: [member('ana', 'Ana', 'host'), member('ben', 'Ben', 'participant')], messages: [], queue: [], poll: null, serverEpochMs: Date.now(), seq });
  });
  await page.route('**/media-fixture/*.webm', route => {
    const range = /bytes=(\d+)-(\d*)/.exec(route.request().headers().range ?? '');
    if (!range) return route.fulfill({ status: 200, contentType: 'video/webm', headers: { 'accept-ranges': 'bytes' }, body: film });
    const start = Number(range[1]);
    const end = range[2] ? Math.min(Number(range[2]), film.length - 1) : film.length - 1;
    return route.fulfill({ status: 206, contentType: 'video/webm', headers: { 'accept-ranges': 'bytes', 'content-range': `bytes ${start}-${end}/${film.length}` }, body: film.subarray(start, end + 1) });
  });
  const descriptor = {
    id: 'm1', workId: 'w1', title: 'Alpha', available: true, subtitles: [],
    sources: [{ id: 'm1-fr', audioTrackId: 'm1-fr', language: 'fr', url: '/media-fixture/m1.webm', mime: 'video/webm', durationSeconds: 60 }]
  };
  const work = {
    id: 'w1', kind: 'film', title: 'Alpha', year: 2000, description: 'Un film de test.', libraryId: 'lib', synthetic: false, posterUrl: null, available: true,
    editions: [{ id: 'e1', label: 'Standard', versions: [{ id: 'v1', label: 'WebM', sources: [{ playbackMediaId: 'm1' }] }] }]
  };
  await page.route('**/api/v1/**', async route => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    if (path.endsWith('/auth/me')) return route.fulfill({ json: { user: { id: 'ben', login: 'ben', displayName: 'Ben', role: 'user' }, csrfToken: 'csrf' } });
    if (path.endsWith('/auth/status')) return route.fulfill({ json: { initialized: true } });
    if (path.endsWith('/libraries')) return route.fulfill({ json: { libraries: [{ id: 'lib', name: 'Films', kind: 'films' }] } });
    if (path.endsWith('/preferences')) return request.method() === 'PUT' ? route.fulfill({ status: 204 }) : route.fulfill({ json: { locale: 'fr' } });
    if (path.endsWith('/catalog')) return route.fulfill({ json: { items: [], total: 0, hasMore: false, offset: 0, limit: 24, notice: '' } });
    if (path.endsWith('/catalog/w1')) return route.fulfill({ json: work });
    if (path.endsWith('/parties/p1/join')) return route.fulfill({ json: { success: true, partyId: 'p1' } });
    if (path.endsWith('/parties/p1')) return route.fulfill({ json: { party, members: [], isMember: true } });
    if (/\/media\/(w1|m1)$/.test(path)) return route.fulfill({ json: descriptor });
    if (path.includes('/account/playback/')) return route.fulfill({ status: 204 });
    if (/\/progress\/./.test(path)) return request.method() === 'GET' ? route.fulfill({ status: 404, json: { error: 'not_found' } }) : route.fulfill({ status: 204 });
    if (path.endsWith('/progress')) return route.fulfill({ json: { items: [], total: 0 } });
    if (path.endsWith('/server')) return route.fulfill({ json: { name: 'Synthetic' } });
    return route.fulfill({ status: 404, json: { error: 'not_found' } });
  });

  const video = page.locator('#player video');
  const paused = () => video.evaluate(node => node.paused);
  const until = (check, message) => page.waitForFunction(check, null, { timeout: 10000 }).catch(() => assert.fail(message));
  const showControls = async () => { await page.mouse.move(300, 200); await page.mouse.move(360, 260); };

  // The link opens the waiting room; this screen says by itself that it is ready.
  await page.goto(`${base}/?party=p1`);
  await page.getByText("Salon d'attente", { exact: false }).first().waitFor();
  for (let i = 0; i < 100 && !sent.some(message => message.type === 'setReady' && message.ready); i += 1) await page.waitForTimeout(100);
  assert.ok(sent.some(message => message.type === 'setReady' && message.ready), 'a loaded film is announced as ready');
  assert.equal(await paused(), true, 'nothing plays before the organiser starts');

  // The end of the countdown is announced by nobody: every screen starts on its own.
  say({ type: 'countdown', seconds: 1, targetServerEpochMs: Date.now() + 1000, position: 5, causedByUserId: 'ana', causedByName: 'Ana', seq: ++seq });
  await until(() => { const v = document.querySelector('#player video'); return !v.paused && v.currentTime > 5.2; }, 'the film starts after the countdown');

  // The panel covers a part of the picture; it must neither shrink nor move it.
  const before = await video.boundingBox();
  await page.getByRole('button', { name: 'Ouvrir le volet communautaire' }).or(page.locator('.pill-trigger')).first().click();
  const panel = page.locator('.community-drawer');
  await panel.waitFor();
  await page.waitForTimeout(500);
  assert.deepEqual(await video.boundingBox(), before, 'the panel leaves the picture where it is');
  const box = await panel.boundingBox();
  assert.ok(box.x > 640 && box.y >= 0 && box.x + box.width <= 1280 && box.y + box.height <= 720, `the panel is a column on the right: ${JSON.stringify(box)}`);
  for (let i = 0; i < 40; i += 1) say({ type: 'newMessage', message: { id: `c${i}`, userId: 'ana', displayName: 'Ana', content: `Message ${i}`, kind: 'chat', createdAt: 1 + i } });
  await page.getByText('Message 39', { exact: true }).waitFor();
  assert.ok(await page.locator('.chat-messages').evaluate(list => list.scrollHeight - list.scrollTop - list.clientHeight < 5), 'the last message is in view');
  await page.getByRole('button', { name: 'Fermer le panneau' }).click();

  // Not the organiser: the button explains, and sends nothing.
  await showControls();
  await page.locator('#player .play-btn').click();
  await page.getByText('Contrôles réservés à l’organisateur').waitFor();
  assert.equal(await paused(), false);
  assert.ok(!sent.some(message => message.type === 'pause' || message.type === 'play'));

  // Paused by a call or by headphones: one button brings this screen back to where the group is.
  await video.evaluate(node => node.pause());
  await page.getByRole('button', { name: 'Reprendre avec le groupe' }).click();
  await until(() => !document.querySelector('#player video').paused, 'playback resumes with the group');

  // The session is over: the film goes on, and its controls answer again.
  say({ type: 'partyEnded', reason: 'La séance a été terminée par l’organisateur.' });
  await page.locator('.party-status-pill').waitFor({ state: 'detached' });
  assert.equal(await paused(), false);
  await showControls();
  await page.locator('#player .play-btn').click();
  await until(() => document.querySelector('#player video').paused, 'the viewer controls their player again');

  // The catalogue refreshes behind a film (libraries, language, artwork): what is playing, or about to, goes on.
  await page.goto(`${base}/films/?work=w1`);
  await page.locator('.hero-cta').click();
  const refresh = () => page.evaluate(() => window.dispatchEvent(new Event('media-locale-saved')));
  await refresh();
  await until(() => document.querySelector('#player[open] video')?.currentTime > 0.3, 'a refresh does not cancel the film being started');
  await refresh();
  await page.waitForTimeout(700);
  assert.equal(await page.locator('#player[open]').count(), 1, 'a refresh does not close the player');
  assert.equal(await paused(), false);

  assert.deepEqual(errors, []);
  console.log('PASS: watch-together journey');
} finally {
  await browser.close();
  server?.kill();
}
