import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

// Synthetic API scenario: proves client behavior, not real filesystem access.
const evidence = fileURLToPath(new URL('../../../docs/evidence/2026-10-25/library-editor/', import.meta.url));
await mkdir(evidence, { recursive: true });
const origin = process.env.MEDIA_EDITOR_TEST_ORIGIN ?? 'http://127.0.0.1:5187';
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 1000 } });
  page.setDefaultTimeout(10000);
  const errors = [], browsed = [];
  page.on('pageerror', error => errors.push(error.message));
  let theme = 'dark', saved;
  const library = { id: 'films', name: 'Films UHD', kind: 'films', nodeId: 'local', root: '/media/films', folders: [{ nodeId: 'local', root: '/media/films' }], enabled: true, userIds: [] };
  const empty = '/tmp/aether-core-empty-local-root';
  // One extension per kind of provider, plus a second metadata source to reorder.
  const provider = (id, name, permission) => ({ enabled: true, allLibraries: true, libraryIds: [], manifest: { id, name, version: '1.0.0', permissions: [permission] } });
  const providers = [
    provider('tmdb', 'Source TMDB', 'metadata.read'), provider('second', 'Source secondaire', 'metadata.read'), provider('pictures', 'Source images', 'images'),
    provider('segments', 'Source segments', 'playback.markers'), provider('captions', 'Source sous-titres', 'subtitles')
  ];
  await page.route('**/api/v1/**', async route => {
    const req = route.request(), url = new URL(req.url()), path = url.pathname;
    let body = {};
    if (path.endsWith('/auth/me')) body = { user: { id: 'admin', login: 'admin', role: 'administrator', sso: false }, csrfToken: 'synthetic-csrf' };
    else if (path.endsWith('/preferences')) body = { theme, locale: 'fr' };
    else if (path.endsWith('/admin/filesystem/browse')) {
      const target = url.searchParams.get('path') ?? '';
      browsed.push(target);
      const directories = {
        '': { path: '', parent: null, directories: [{ name: '/', path: '/' }] },
        '/': { path: '/', parent: '', directories: [{ name: 'Films_UHD', path: '/Films_UHD' }, { name: 'tmp', path: '/tmp' }] },
        '/tmp': { path: '/tmp', parent: '/', directories: [{ name: 'aether-core-empty-local-root', path: empty }] },
        [empty]: { path: empty, parent: '/tmp', directories: [] },
        '/Films_UHD': { path: '/Films_UHD', parent: '/', directories: [{ name: 'Animation', path: '/Films_UHD/Animation' }] },
        '/Films_UHD/Animation': { path: '/Films_UHD/Animation', parent: '/Films_UHD', directories: [] },
        '/media/films': { path: '/media/films', parent: '/media', directories: [] }
      };
      body = directories[target];
      if (!body) { await route.fulfill({ status: 403, json: { error: 'Dossier non autorisé.' } }); return; }
    }
    else if (path.endsWith('/admin/libraries/films') && req.method() === 'PUT') {
      assert.equal(req.headers()['x-csrf-token'], 'synthetic-csrf');
      saved = req.postDataJSON(); Object.assign(library, saved); body = library;
    }
    else if (path.endsWith('/admin/libraries')) body = { libraries: [library] };
    else if (path.endsWith('/libraries')) body = { libraries: [{ id: 'films', name: library.name, kind: 'films' }] };
    else if (path.endsWith('/admin/nodes')) body = { nodes: [] };
    else if (path.endsWith('/admin/extensions/repositories')) body = { repositories: [] };
    else if (path.endsWith('/admin/extensions/catalogue')) body = { entries: [] };
    else if (path.endsWith('/admin/extensions')) body = { extensions: providers };
    else if (path.endsWith('/admin/tasks')) body = [];
    else if (path.endsWith('/admin/artwork/jobs')) body = [];
    else if (path.endsWith('/admin/roots')) body = { roots: [empty] };
    else if (path.endsWith('/admin/users')) body = { users: [] };
    else if (path.endsWith('/admin/groups')) body = { groups: [] };
    else if (path.endsWith('/admin/oidc') || path.endsWith('/auth/oidc/status')) body = { enabled: false };
    else if (path.endsWith('/admin/api-keys')) body = { keys: [] };
    else if (path.endsWith('/admin/settings') || path.endsWith('/server')) body = { serverName: 'Aether', welcomeMessage: '' };
    else if (path.endsWith('/health')) body = { status: 'ok', mode: 'standalone' };
    else if (path.endsWith('/scan')) body = { status: 'idle', discovered: 0, probed: 0, reused: 0, errors: [] };
    await route.fulfill({ json: body });
  });
  const url = `${origin}/app/admin/libraries/#libraries-section`;
  await page.goto(url);
  await page.getByRole('button', { name: 'Gérer Films UHD', exact: true }).click().catch(async error => { console.error(await page.locator('body').innerText(), errors); throw error; });
  const editor = page.locator('dialog.library-editor');
  /** Opens a section with the tabs, or with the list that replaces them on a phone. */
  async function section(name) {
    if (await editor.getByRole('tablist').isVisible()) await editor.getByRole('tab', { name, exact: true }).click();
    else await editor.getByLabel('Rubrique', { exact: true }).selectOption({ label: name });
    await editor.getByRole('tabpanel', { name, exact: true }).waitFor();
  }
  const mode = (feature, value) => editor.getByRole('group', { name: feature }).getByRole('radio', { name: value, exact: true }).check();
  await section('Sources et dossiers');
  await editor.getByLabel('Dossier', { exact: true }).fill(empty);
  await editor.getByRole('button', { name: 'Parcourir…', exact: true }).click();
  const picker = page.locator('dialog.path-picker-dialog');
  await picker.getByText(/^Ce dossier ne contient aucun sous-dossier\./).waitFor();
  await picker.getByRole('button', { name: 'Dossier parent', exact: true }).click();
  await page.waitForFunction(() => document.querySelector('#picker-path-input')?.value === '/tmp');
  await page.waitForTimeout(150);
  assert.equal(await picker.locator('#picker-path-input').inputValue(), '/tmp', 'navigation must not reset to initialPath');
  await picker.getByRole('button', { name: 'Racines / lecteurs', exact: true }).click();
  await picker.getByRole('button', { name: '/', exact: true }).click();
  await picker.getByRole('button', { name: 'Films_UHD', exact: true }).click();
  await page.waitForFunction(() => document.querySelector('#picker-path-input')?.value === '/Films_UHD');
  await picker.getByRole('button', { name: 'Sélectionner ce dossier', exact: true }).waitFor();
  await picker.locator('#picker-path-input').fill('/not-authorized');
  await picker.locator('#picker-path-input').press('Enter');
  await picker.getByRole('alert').waitFor();
  assert.equal(await picker.getByRole('button', { name: 'Sélectionner ce dossier', exact: true }).isDisabled(), true);
  await picker.locator('#picker-path-input').fill('/Films_UHD/Animation');
  await picker.locator('#picker-path-input').press('Enter');
  await page.waitForFunction(() => document.querySelector('#picker-path-input')?.value === '/Films_UHD/Animation');
  await picker.getByRole('button', { name: 'Sélectionner ce dossier', exact: true }).click();
  await editor.getByRole('button', { name: 'Parcourir…', exact: true }).click();
  await picker.waitFor({ state: 'visible' });
  await picker.press('Escape');
  await picker.waitFor({ state: 'hidden' });
  assert.equal(await editor.getByLabel('Dossier', { exact: true }).inputValue(), '/Films_UHD/Animation');
  await editor.getByRole('button', { name: 'Ajouter ce dossier', exact: true }).click();
  assert.equal(await editor.getByText('/Films_UHD/Animation', { exact: true }).count(), 1);
  await section('Général');
  await editor.getByLabel('Dossiers ou motifs à exclure', { exact: true }).fill('Bonus');
  await editor.getByText('Suivre les changements des dossiers', { exact: true }).click();
  await editor.getByLabel('Préférer les titres intégrés aux fichiers', { exact: true }).check();
  await section('Métadonnées');
  await editor.getByLabel('Langue des métadonnées', { exact: true }).selectOption('fr-CA');
  await editor.getByRole('checkbox', { name: /^Lire les fichiers NFO locaux/ }).uncheck();
  await editor.getByLabel('Relire les métadonnées locales', { exact: true }).selectOption('30');
  await editor.getByLabel('Actualiser les métadonnées en ligne', { exact: true }).selectOption('90');
  await editor.getByRole('checkbox', { name: 'Regrouper automatiquement les films d’une collection' }).uncheck();
  await section('Images');
  await editor.getByRole('checkbox', { name: 'Logos', exact: true }).uncheck();
  const imageLanguages = editor.getByLabel('Langues recherchées, dans l’ordre', { exact: true });
  await imageLanguages.fill('fr-CA, en');
  await section('Lecture');
  await mode('Aperçus dans la barre de lecture', 'Activé');
  await editor.getByLabel('Intervalle (s)', { exact: true }).fill('5');
  await editor.getByLabel('Largeur (px)', { exact: true }).fill('640');
  await mode('Afficher les images des chapitres', 'Désactivé');
  await mode('Détecter les intros avec les extensions activées', 'Activé');
  await section('Sous-titres');
  await editor.getByLabel('Sous-titres intégrés', { exact: true }).selectOption('block_all');
  await editor.getByRole('checkbox', { name: /^Autoriser la recherche manuelle de sous-titres/ }).check();
  await editor.getByRole('checkbox', { name: /^Exiger une correspondance exacte du fichier/ }).uncheck();
  await section('Fournisseurs');
  const metadata = editor.getByRole('region', { name: 'Métadonnées', exact: true });
  await metadata.getByRole('checkbox', { name: 'Source TMDB' }).waitFor();
  await metadata.getByRole('button', { name: 'Monter Source secondaire', exact: true }).click();
  assert.match(await metadata.getByRole('listitem').first().innerText(), /Source secondaire/);
  await editor.getByRole('region', { name: 'Images', exact: true }).getByRole('checkbox', { name: 'Source images' }).uncheck();
  for (const color of ['dark', 'light']) {
    theme = color;
    await page.evaluate(color => { document.documentElement.dataset.theme = color; }, color);
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      for (const [name, file] of [['Général', 'editor'], ['Sources et dossiers', 'sources'], ['Métadonnées', 'options'], ['Images', 'images'], ['Lecture', 'trickplay'], ['Sous-titres', 'subtitles'], ['Fournisseurs', 'providers'], ['Accès', 'access']]) {
        await section(name);
        assert.equal(await editor.evaluate(el => [el, el.querySelector('.editor-content')].every(box => box.scrollWidth <= box.clientWidth + 1)), true, `${color} ${width} ${name}: overflow`);
        await page.screenshot({ path: `${evidence}/${file}-${color}-${width}.png` });
      }
    }
  }
  await editor.getByRole('button', { name: 'Enregistrer', exact: true }).click();
  await editor.waitFor({ state: 'hidden' });
  const expected = {
    preferredMetadataLanguage: 'fr-CA', readLocalNfo: false, fetchLogo: false, fetchPoster: true, automaticRefreshIntervalDays: 30, onlineRefreshIntervalDays: 90,
    automaticCollections: false, preferEmbeddedTitles: true, realtimeMonitoring: false, embeddedSubtitlePolicy: 'block_all', subtitleDownloadEnabled: true, subtitleRequireHash: false,
    trickplayMode: 'enabled', trickplayIntervalSeconds: 5, trickplayWidth: 640, chapterImagesMode: 'disabled', introDetectionMode: 'enabled', artworkLanguages: ['fr-CA', 'en'],
    metadataProviders: [{ id: 'second', enabled: false }, { id: 'tmdb', enabled: true }], imageProviders: [{ id: 'pictures', enabled: false }], segmentProviders: [], subtitleProviders: []
  };
  for (const [key, value] of Object.entries(expected)) assert.deepEqual(saved.options[key], value, key);
  assert.equal(saved.excludedPatterns, 'Bonus');
  assert.deepEqual(saved.folders, [{ nodeId: 'local', root: '/media/films' }, { nodeId: 'local', root: '/Films_UHD/Animation' }]);
  assert.ok(browsed.includes('/tmp'));
  await page.reload();
  await page.getByRole('button', { name: 'Gérer Films UHD', exact: true }).click();
  await section('Lecture');
  assert.equal(await editor.getByLabel('Intervalle (s)', { exact: true }).inputValue(), '5');
  assert.equal(await editor.getByRole('group', { name: 'Afficher les images des chapitres' }).getByRole('radio', { name: 'Désactivé', exact: true }).isChecked(), true);
  await section('Fournisseurs');
  await metadata.getByRole('listitem').first().getByText('Source secondaire').waitFor();
  await section('Images');
  assert.equal(await imageLanguages.inputValue(), 'fr-CA, en');
  await editor.getByRole('button', { name: 'Annuler', exact: true }).click();
  assert.deepEqual(errors, []);
  console.log('PASS (synthetic API): directory navigation, advanced settings payload, provider priority, reload/reopen, dark/light desktop/mobile.');
} finally { await browser.close(); }

