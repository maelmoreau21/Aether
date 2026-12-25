import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

// Synthetic API contract/layout checks; the real API scenario is test-admin-live.mjs.
const evidence = fileURLToPath(new URL('../../../docs/evidence/2026-10-19/settings-expanded/', import.meta.url));
await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const page = await browser.newPage(); page.setDefaultTimeout(10000); page.setDefaultNavigationTimeout(30000);
  const errors = []; page.on('pageerror', e => errors.push(e.message));
  let role = 'administrator', theme = 'dark', launches = 0, backupLaunches = 0, backupRuns = 0, failSave = false, failRead = false, available = true, triggerCount = 0;
  let preferences = { theme, locale: 'fr' };
  let server = { serverName: 'Aether', welcomeMessage: '' };
  let avatar = null;
  const refreshModes = [];
  const library = { id: 'films', name: 'Films de test', kind: 'films', nodeId: 'local', root: '/media/films', enabled: true, userIds: [] };
  const archive = { available: true, running: false, archives: [], reason: null };
  const task = (id, kind, name, category, libraryId = null) => ({ id, kind, name, description: `Description ${name}`, category, state: 'idle', progress: null, nextRunAt: null, lastRun: null, reason: null, libraryId, libraryKind: libraryId, warningsCount: 0, issues: [], triggers: [] });
  const scan = task('scan-films', 'scan', 'Films de test', 'Bibliothèques', 'films'), backup = task('backup', 'backup', 'Sauvegarde', 'Maintenance');
  await page.route('**/api/v1/**', async route => {
    const req = route.request(), path = new URL(req.url()).pathname, method = req.method(); let body;
    if (['PUT', 'POST', 'DELETE'].includes(method)) assert.equal(req.headers()['x-csrf-token'], 'synthetic-csrf');
    if (path.endsWith('/auth/me')) body = { user: { id: 'admin', login: 'admin', role, sso: false }, csrfToken: 'synthetic-csrf' };
    else if (path.endsWith('/admin/settings')) { if (method === 'PUT') { server = req.postDataJSON(); await route.fulfill({ status: 204 }); return; } body = server; }
    else if (path.endsWith('/server')) body = { ...server, clusterEnabled: true };
    else if (path.endsWith('/admin/network')) body = { publicUrl: 'http://127.0.0.1:5187', secureCookies: false, webPath: '/app/', apiPath: '/api/v1/' };
    else if (path.endsWith('/account/avatar')) {
      if (method === 'PUT') avatar = req.postDataBuffer();
      if (method === 'DELETE') avatar = null;
      if (method !== 'GET') { await route.fulfill({ status: 204 }); return; }
      await route.fulfill(avatar ? { contentType: 'image/png', body: avatar } : { status: 404 }); return;
    }
    else if (path.endsWith('/preferences')) {
      if (method === 'PUT') { preferences = { ...preferences, ...req.postDataJSON() }; await route.fulfill({ status: 204 }); return; }
      body = { ...preferences, theme };
    }
    else if (/\/admin\/tasks\/[^/]+\/triggers(\/[^/]+)?$/.test(path)) {
      if (failSave) { await route.fulfill({ status: 403 }); return; }
      const [, taskId, , triggerId] = /tasks\/([^/]+)\/(triggers)\/?([^/]*)$/.exec(path), target = taskId === 'backup' ? backup : scan;
      if (method === 'POST') target.triggers.push({ id: `trigger-${++triggerCount}`, timeOfDayMinutes: null, dayOfWeek: null, intervalMinutes: null, maxRuntimeSeconds: null, enabled: true, nextFireAt: 1792447200, ...req.postDataJSON() });
      if (method === 'PUT') Object.assign(target.triggers.find(item => item.id === triggerId), req.postDataJSON());
      if (method === 'DELETE') target.triggers = target.triggers.filter(item => item.id !== triggerId);
      body = target;
    }
    else if (path.endsWith('/admin/tasks/backup/run')) { backupRuns++; body = {}; }
    else if (path.endsWith('/admin/tasks')) { if (failRead) { await route.fulfill({ status: 503 }); return; } body = [scan, { ...backup, reason: available ? null : 'Clé de sauvegarde absente' }]; }
    else if (path.endsWith('/admin/artwork/jobs')) body = [];
    else if (path.endsWith('/admin/activity')) body = { sessions: [] };
    else if (path.endsWith('/admin/extensions')) body = { extensions: [] };
    else if (path.endsWith('/admin/extensions/repositories')) body = { repositories: [] };
    else if (path.endsWith('/admin/extensions/catalogue')) body = { entries: [] };
    else if (path.endsWith('/admin/system/memory')) { await route.fulfill({ status: 404 }); return; }
    else if (path.endsWith('/account/avatar/policy')) body = { uploadAllowed: true, removeAllowed: true };
    else if (path.endsWith('/admin/backups')) { if (method === 'POST') backupLaunches++; body = { ...archive, available }; }
    else if (path.endsWith('/admin/libraries/films/scan')) { if (method === 'POST') { launches++; refreshModes.push(req.postDataJSON()?.mode); } body = { status: 'completed', discovered: 2, probed: 1, reused: 1, errors: [], errorsCount: 0 }; }
    else if (path.endsWith('/admin/libraries')) body = { libraries: [library] };
    else if (path.endsWith('/libraries')) body = { libraries: [{ id: 'films', name: library.name, kind: 'films' }] };
    else if (path.endsWith('/admin/users')) body = { users: [{ id: 'admin', login: 'admin', role: 'administrator', sso: false }] };
    else if (path.endsWith('/admin/groups')) body = { groups: [] };
    else if (path.endsWith('/admin/api-keys')) body = { keys: [] };
    else if (path.endsWith('/admin/nodes')) body = { nodes: [] };
    else if (path.endsWith('/admin/roots')) body = { roots: ['/media'] };
    else if (path.endsWith('/admin/oidc') || path.endsWith('/auth/oidc/status')) body = { enabled: false };
    else if (path.endsWith('/health')) body = { status: 'ok', mode: 'standalone' };
    else body = { name: 'Aether' };
    await route.fulfill({ json: body });
  });
  const url = 'http://127.0.0.1:5187/app/admin/libraries/';
  async function goTask(id) { await page.goto(`${url}#tasks-section${id ? `?task=${id}` : ''}`); await page.locator('#tasks-section').waitFor({ state: 'visible' }); }
  // Sections grouped behind one entry of the menu open from the tabs of that entry.
  const tabParents = { network: 'general', playback: 'general' };
  async function nav(id) {
    const toggle = page.locator('.mobile-menu-toggle'); if (await toggle.isVisible() && await toggle.getAttribute('aria-expanded') === 'false') await toggle.click();
    await page.locator(`.admin-sidebar a[href$="#${tabParents[id] ?? id}-section"]:visible`).click();
    if (tabParents[id]) await page.locator(`main a[href$="#${id}-section"]:visible, .admin-tabs a[href$="#${id}-section"]:visible`).first().click();
    await page.locator(`#${id}-section`).waitFor({ state: 'visible' });
  }
  async function noOverflow(context) { assert.equal(await page.locator('main').evaluate(el => el.scrollWidth > el.clientWidth + 1), false, context); }
  const editor = page.getByRole('dialog', { name: 'Ajouter un déclencheur' });
  async function saveInterval(minutes) {
    await page.getByRole('button', { name: 'Ajouter un déclencheur' }).click();
    await editor.getByRole('combobox', { name: 'Type de déclencheur' }).selectOption('interval');
    await editor.getByRole('combobox', { name: 'Intervalle' }).selectOption(String(minutes));
    await editor.getByRole('button', { name: 'Ajouter', exact: true }).click();
  }
  const added = () => page.getByText('Déclencheur ajouté.', { exact: true }).waitFor();
  const noTrigger = () => page.getByText(/^Aucun déclencheur/).waitFor();
  const loadFailure = page.getByRole('alert').filter({ hasText: 'Impossible de charger les tâches planifiées.' });
  await goTask(); await page.locator('.task-row').nth(1).waitFor();
  assert.equal(await page.locator('.task-row').count(), 2);
  await page.getByRole('button', { name: 'Lancer Analyser Films de test', exact: true }).click(); 
  await page.waitForTimeout(200); assert.equal(launches, 1);
  await page.locator('.task-link', { hasText: 'Analyser Films de test' }).click();
  await page.getByRole('heading', { name: 'Analyser Films de test' }).waitFor(); assert.match(page.url(), /task=scan-films/);
  await saveInterval(60); await added(); assert.equal(scan.triggers[0].intervalMinutes, 60);
  await page.reload(); await page.locator('.trigger-row', { hasText: 'Toutes les heures' }).waitFor();
  await page.getByRole('checkbox', { name: 'Activé' }).click(); await page.getByRole('checkbox', { name: 'Désactivé' }).waitFor(); assert.equal(scan.triggers[0].enabled, false);
  await page.getByRole('button', { name: 'Supprimer le déclencheur' }).click(); await noTrigger(); assert.equal(scan.triggers.length, 0);
  failSave = true; await saveInterval(1440); await editor.getByRole('alert').waitFor(); assert.equal(scan.triggers.length, 0);
  await editor.getByRole('button', { name: 'Annuler', exact: true }).click(); failSave = false;
  // The browser itself refuses a time limit over a week: nothing is sent.
  await page.getByRole('button', { name: 'Ajouter un déclencheur' }).click();
  await editor.getByRole('spinbutton', { name: /^Limite de temps/ }).fill('200'); await editor.getByRole('button', { name: 'Ajouter', exact: true }).click();
  assert.equal(await editor.getByRole('spinbutton', { name: /^Limite de temps/ }).evaluate(input => input.validity.rangeOverflow), true); assert.equal(await editor.isVisible(), true); assert.equal(scan.triggers.length, 0);
  await editor.getByRole('button', { name: 'Annuler', exact: true }).click();
  await saveInterval(1440); await added();
  await page.getByRole('link', { name: 'Tâches planifiées', exact: true }).and(page.locator('.back')).click(); await page.locator('.task-row').first().waitFor();
  await page.goBack(); await page.locator('.trigger-row', { hasText: 'Toutes les 24 heures' }).waitFor();
  await goTask('backup'); await saveInterval(120); await added(); assert.equal(backup.triggers[0].intervalMinutes, 120);
  await page.getByRole('button', { name: 'Supprimer le déclencheur' }).click(); await noTrigger(); assert.equal(backup.triggers.length, 0);
  await page.getByRole('button', { name: 'Lancer Sauvegarder le serveur' }).click(); await page.getByText(/^Tâche « Sauvegarder le serveur » mise en file/).waitFor(); assert.equal(backupRuns, 1);
  await nav('backups'); await page.getByRole('button', { name: 'Créer une sauvegarde', exact: true }).click(); await page.locator('#backups-section [role=status]').filter({ hasText: /^Sauvegarde créée/ }).waitFor(); assert.equal(backupLaunches, 1);
  available = false; await page.reload(); await page.getByText('Clé de sauvegarde absente').or(page.locator('#backups-section .notice')).first().waitFor();
  assert.equal(await page.getByRole('button', { name: 'Créer une sauvegarde', exact: true }).isDisabled(), true);
  await goTask(); await page.getByRole('button', { name: 'Lancer Sauvegarder le serveur' }).waitFor(); assert.equal(await page.getByRole('button', { name: 'Lancer Sauvegarder le serveur' }).isDisabled(), true); available = true;
  failRead = true; await page.reload(); await loadFailure.waitFor(); failRead = false;
  await loadFailure.getByRole('button', { name: 'Réessayer' }).click(); await loadFailure.waitFor({ state: 'hidden' }); await page.locator('.task-row').first().waitFor();
  for (const selectedTheme of ['light', 'dark']) {
    theme = selectedTheme;
    await goTask(); await page.reload(); await page.locator('.task-row').first().waitFor();
    assert.equal(await page.locator('html').getAttribute('data-theme'), theme);
    for (const width of [360, 390, 768, 1024, 1440]) {
      await page.setViewportSize({ width, height: 1000 }); await goTask(); await noOverflow(`${theme}/${width}/list`);
      if ([390, 1440].includes(width)) await page.screenshot({ path: `${evidence}/tasks-${theme}-${width}.png`, fullPage: true, animations: 'disabled' });
      await page.locator('.task-link', { hasText: 'Analyser Films de test' }).click(); await page.locator('.trigger-row', { hasText: 'Toutes les 24 heures' }).waitFor(); await noOverflow(`${theme}/${width}/detail`);
      if ([390, 1440].includes(width)) await page.screenshot({ path: `${evidence}/trigger-${theme}-${width}.png`, fullPage: true, animations: 'disabled' });
    }
    for (const id of ['general', 'playback', 'network', 'users', 'groups', 'libraries', 'nodes', 'backups', 'api-keys', 'extensions']) { await nav(id); await noOverflow(`${theme}/${id}`); }
    for (const width of [390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      for (const id of ['libraries', 'general', 'network']) { await nav(id); await page.screenshot({ path: `${evidence}/${id}-${theme}-${width}.png`, fullPage: true, animations: 'disabled' }); }
    }
    for (const width of [360, 1440]) {
      await page.setViewportSize({ width, height: 1000 }); await page.goto('http://127.0.0.1:5187/app/settings/#account');
      for (const id of ['account', 'playback', 'display', 'languages', 'notifications', 'security', 'devices', 'about']) {
        await page.locator(`.settings-nav a[href$="#${id}"]`).click(); await page.locator(`.settings-nav a[href$="#${id}"][aria-current="page"]`).waitFor(); await noOverflow(`${theme}/${width}/${id}`);
      }
      await page.locator('.settings-nav a[href$="#playback"]').click();
      await page.getByLabel('Décalage audio (secondes)', { exact: true }).waitFor();
      await page.screenshot({ path: `${evidence}/settings-${theme}-${width}.png`, fullPage: true, animations: 'disabled' });
    }
  }
  await page.goto(`${url}#general-section`);
  await page.getByLabel('Nom du serveur', { exact: true }).fill('Cinéma familial');
  await page.getByLabel('Message d’accueil', { exact: true }).fill('Bienvenue <script>texte</script>');
  await page.getByRole('button', { name: 'Enregistrer', exact: true }).click();
  await page.getByText('Paramètres enregistrés.', { exact: true }).waitFor(); assert.equal(server.serverName, 'Cinéma familial');
  await nav('libraries');
  await page.getByRole('button', { name: 'Actualiser toutes les bibliothèques' }).click();
  await page.getByLabel('Mode d’actualisation', { exact: true }).selectOption('missing_metadata');
  await page.getByRole('dialog').getByRole('button', { name: 'Actualiser', exact: true }).click();
  await page.getByRole('dialog').waitFor({ state: 'hidden' }); assert.equal(refreshModes.at(-1), 'missing_metadata');
  const refreshLabels = { new_only: 'Actualiser en gardant les descriptions existantes', missing_metadata: 'Compléter les descriptions manquantes', full: 'Tout réanalyser (plus lent)' };
  for (const mode of ['new_only','missing_metadata','full']) {
    await page.getByRole('button', { name: 'Gérer Films de test', exact: true }).click();
    await page.locator('dialog.library-editor').getByRole('button', { name: refreshLabels[mode], exact: true }).click();
    await page.locator('dialog.library-editor').waitFor({ state: 'hidden' }); assert.equal(refreshModes.at(-1), mode);
  }
  await page.goto('http://127.0.0.1:5187/app/settings/#account');
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9Zl1sAAAAASUVORK5CYII=', 'base64');
  await page.locator('.avatar-editor input[type=file]').setInputFiles({ name: 'profile.png', mimeType: 'image/png', buffer: png });
  await page.locator('.avatar-editor').getByRole('status').filter({ hasNotText: 'Enregistrement' }).waitFor(); assert.ok(avatar);
  const removed = page.waitForResponse(r => r.url().endsWith('/account/avatar') && r.request().method() === 'DELETE');
  await page.getByRole('button', { name: 'Supprimer l’avatar', exact: true }).click(); await removed; assert.equal(avatar, null);
  await page.locator('.settings-nav a[href$="#playback"]').click();
  await page.getByLabel('Décalage audio (secondes)', { exact: true }).fill('1.5');
  await page.getByLabel('Décalage des sous-titres (secondes)', { exact: true }).fill('-2');
  const offsetSaved = page.waitForResponse(r => r.url().endsWith('/preferences') && r.request().method() === 'PUT' && r.request().postDataJSON()?.offsets?.subtitle === -2);
  await page.getByLabel('Décalage des sous-titres (secondes)', { exact: true }).press('Tab');
  await offsetSaved;
  assert.deepEqual(preferences.offsets, { audio: 1.5, subtitle: -2 });
  await page.reload(); assert.equal(await page.getByLabel('Décalage audio (secondes)', { exact: true }).inputValue(), '1.5');
  library.name = 'Bibliothèque_Cinéma_Archives_Françaises_'.repeat(6);
  await page.setViewportSize({ width: 360, height: 1000 }); await goTask(); await page.reload(); await noOverflow('long library name');
  await page.locator('.task-link').first().focus(); await page.keyboard.press('Enter'); await page.locator('.trigger-row').waitFor(); await noOverflow('long detail name');
  await goTask('missing'); await page.getByRole('heading', { name: 'Tâche introuvable' }).waitFor();
  role = 'user'; await page.reload(); await page.getByText('Accès refusé', { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  console.log('PASS: general/network pages, avatar upload/delete, library refresh modes, task list/detail/history/direct URLs; scan/backup trigger add/delete, errors, limits, CSRF; 2 themes × 5 widths; settings tabs/offset persistence; long names and role denial (mock API).');
} finally { await browser.close(); }
