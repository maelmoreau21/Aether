<script lang="ts">
  import { untrack } from 'svelte';
  import { get } from 'svelte/store';
  import { goto } from '$app/navigation';
  import { resolve } from '$app/paths';
  import { page } from '$app/state';
  import { session } from '../auth/session';
  import { editor, type EditTarget } from './editor.svelte';
  import { correctTrack, reloadMusic, trackDetail, type LibraryTrack } from './library.svelte';
  import { musicPath } from './links';
  import { musicQueue } from './queue';
  import Icon from '../ui/Icon.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import { t, type TranslationKey } from '../i18n';

  /** Corrects a title, an album or an artist. The server keeps the corrections; the files are never touched. */
  let { target: opened }: { target: EditTarget } = $props();
  const target = untrack(() => opened);
  const kind = 'track' in target ? 'track' : target.album === undefined ? 'artist' : 'album';
  const selection = 'track' in target ? { track: target.track }
    : { artist: target.artist, ...(target.album === undefined ? {} : { album: target.album }), library: target.library ?? '' };
  const heading: TranslationKey = kind === 'track' ? 'edit_track' : kind === 'album' ? 'edit_album' : 'edit_artist';

  type Field = 'title' | 'artist' | 'album' | 'albumArtist' | 'trackNumber' | 'discNumber';
  type Values = Partial<Record<Field, string | number | null>>;
  const fields: { name: Field; label: TranslationKey; number?: boolean; required?: boolean }[] = kind === 'track' ? [
    { name: 'title', label: 'title', required: true }, { name: 'artist', label: 'artist' }, { name: 'album', label: 'album' },
    { name: 'albumArtist', label: 'music_album_artist' }, { name: 'trackNumber', label: 'music_track_number', number: true }, { name: 'discNumber', label: 'music_disc_number', number: true }
  ] : kind === 'album' ? [{ name: 'album', label: 'title', required: true }, { name: 'albumArtist', label: 'artist' }]
    : [{ name: 'albumArtist', label: 'music_artist_name', required: true }];

  const valuesOf = (track: LibraryTrack): Values => ({ title: track.title, artist: track.artist, album: track.album, albumArtist: track.albumArtist, trackNumber: track.trackNumber ?? null, discNumber: track.discNumber ?? null });
  let initial: Values = 'track' in target ? {} : { album: target.album, albumArtist: target.artist };
  let values = $state<Values>({ ...initial });
  let image = $state('track' in target ? null : target.imageUrl);
  let edited = $state('edited' in target && target.edited === true);
  let ready = $state(kind !== 'track');
  let busy = $state(false);
  let failed = $state(false);
  let file = $state<File>();
  let preview = $state('');

  let dialog = $state<HTMLDialogElement>();
  $effect(() => { const node = dialog; untrack(() => { if (node && !node.open) node.showModal(); }); });

  if ('track' in target) trackDetail(target.track).then(track => {
    initial = valuesOf(track);
    values = { ...initial };
    image = track.coverUrl;
    edited = track.edited === true;
    ready = true;
  }).catch(() => { failed = true; });

  function choose(event: Event & { currentTarget: HTMLInputElement }) {
    file = event.currentTarget.files?.[0];
    preview = '';
    if (!file) return;
    // The security policy of the application allows `data:` pictures, not `blob:` ones.
    const reader = new FileReader();
    reader.onload = () => { preview = String(reader.result); };
    reader.readAsDataURL(file);
  }

  async function send(path: string, method: string, body?: BodyInit, type = 'application/json') {
    const response = await fetch(`/api/v1/admin/music/${path}`, {
      method, body, headers: { 'x-csrf-token': get(session)?.csrfToken ?? '', 'content-type': type }, signal: AbortSignal.timeout(60_000)
    });
    if (!response.ok) throw new Error(String(response.status));
  }
  async function act(action: () => Promise<void>) {
    busy = true;
    failed = false;
    try { await action(); dialog?.close(); } catch { failed = true; } finally { busy = false; }
  }

  const changes = () => Object.fromEntries(fields.flatMap(({ name, number }) => {
    const value = number ? (typeof values[name] === 'number' ? values[name] : null) : String(values[name] ?? '').trim();
    return value === initial[name] ? [] : [[name, value]];
  }));

  function save(event: SubmitEvent) {
    event.preventDefault();
    void act(async () => {
      const changed = changes();
      // The picture first: it is found under the former name, and follows the new one.
      if (file) {
        const query = new URLSearchParams(kind === 'artist' ? { name: String(initial.albumArtist) } : selection as Record<string, string>);
        await send(`${kind === 'artist' ? 'artists/image' : 'cover'}?${query}`, 'PUT', file, file.type);
      }
      if (Object.keys(changed).length) await send('metadata', 'PUT', JSON.stringify({ selection, changes: changed }));
      if (file || Object.keys(changed).length) await show(changed);
    });
  }
  const reset = () => act(async () => { await send('metadata', 'PUT', JSON.stringify({ selection, reset: true })); await show(null); });
  const removePicture = () => act(async () => { await send(`artists/image?${new URLSearchParams({ name: String(initial.albumArtist) })}`, 'DELETE'); await show({}); });

  /** Brings the pages and the player up to date; `null` when the files' own information is back. */
  async function show(changed: Record<string, unknown> | null) {
    if ('track' in target) { correctTrack(await trackDetail(target.track)); return; }
    const { album, artist } = target;
    reloadMusic();
    const ids = $musicQueue.tracks.filter(track => (track.albumArtist || track.artist) === artist && (album === undefined || track.album === album)).slice(0, 50).map(track => track.id);
    void Promise.all(ids.map(id => trackDetail(id).then(correctTrack).catch(() => {})));
    const parameters = page.url.searchParams;
    if (!page.route.id?.includes('music') || parameters.get('artist') !== artist) return;
    // The page shown no longer exists under its former address. The files' names are unknown here: back to the library.
    if (changed === null) await goto(resolve(musicPath({ library: target.library })), { replace: true });
    else await goto(resolve(musicPath({
      album: String(changed.album ?? parameters.get('album') ?? '') || undefined, artist: String(changed.albumArtist ?? artist) || undefined, library: target.library
    })), { replace: true });
  }
</script>

<dialog bind:this={dialog} aria-labelledby="music-editor-title" onclose={() => editor.target = null}>
  <form onsubmit={save}>
    <header>
      <h2 id="music-editor-title">{$t(heading)}</h2>
      <button type="button" class="close" onclick={() => dialog?.close()} aria-label={$t('close')}><Icon name="close" size={20} /></button>
    </header>
    <div class="body">
      <div class="picture">
        <span class="art" class:circular={kind === 'artist'}>{#if preview}<img src={preview} alt="" />{:else}<MusicArtwork src={image} label={String(values.albumArtist ?? '')} circular={kind === 'artist'} width={640} />{/if}</span>
        <label class="choose"><input type="file" accept="image/png,image/jpeg,image/webp" onchange={choose} disabled={!ready || busy} />{$t(kind === 'artist' ? 'music_choose_photo' : 'music_choose_cover')}</label>
        {#if kind === 'artist' && image && !preview}<button type="button" class="plain" disabled={busy} onclick={removePicture}>{$t('music_remove_photo')}</button>{/if}
      </div>
      <div class="fields">
        {#each fields as { name, label, number, required } (name)}
          <label class:half={number}><span>{$t(label)}</span>
            {#if number}<input type="number" min="0" max="9999" bind:value={values[name]} disabled={!ready || busy} />
            {:else}<input type="text" maxlength="256" {required} bind:value={values[name]} disabled={!ready || busy} />{/if}
          </label>
        {/each}
        <p class="hint">{$t(kind === 'album' ? 'edit_album_hint' : kind === 'artist' ? 'edit_artist_hint' : 'edit_track_hint')}</p>
        {#if failed}<p class="error" role="alert">{$t('music_edit_failed')}</p>{/if}
      </div>
    </div>
    <footer>
      {#if edited}<button type="button" class="plain" disabled={!ready || busy} onclick={reset}>{$t('music_edit_reset')}</button>{/if}
      <button type="button" class="secondary" onclick={() => dialog?.close()}>{$t('cancel')}</button>
      <button type="submit" class="primary" disabled={!ready || busy}>{$t('save')}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog { width: min(680px, calc(100vw - 32px)); max-width: none; max-height: min(90dvh, 820px); margin: auto; padding: 0; overflow: hidden; border: 1px solid var(--line); border-radius: var(--r-lg); background: var(--bg-2); color: var(--tx); box-shadow: var(--shadow); }
  dialog[open] { display: flex; animation: rise var(--t-med) var(--ease); }
  dialog::backdrop { background: rgb(6 8 14 / 0.6); backdrop-filter: blur(6px); }
  @keyframes rise { from { opacity: 0; transform: translateY(12px); } }
  form { display: flex; flex: 1; flex-direction: column; min-width: 0; min-height: 0; }
  header { display: flex; align-items: center; justify-content: space-between; flex: none; padding: 18px 16px 8px 24px; }
  h2 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -0.02em; }
  .close { display: grid; place-items: center; width: 44px; height: 44px; padding: 0; border: 0; border-radius: var(--r-md); background: none; color: var(--mu); cursor: pointer; }
  .close:hover { background: var(--pn); color: var(--tx); }
  .body { display: grid; grid-template-columns: 180px minmax(0, 1fr); gap: 28px; min-height: 0; padding: 12px 24px 24px; overflow-y: auto; overscroll-behavior: contain; }
  .picture { display: grid; align-content: start; justify-items: center; gap: 10px; }
  .art { display: block; width: 180px; height: 180px; border-radius: var(--r-md); overflow: hidden; }
  .circular { border-radius: 50%; corner-shape: round; }
  .art img { width: 100%; height: 100%; object-fit: cover; }
  .choose { position: relative; display: grid; place-items: center; width: 100%; min-height: 44px; padding: 0 12px; border-radius: var(--r-md); background: var(--pn-2); font-size: 14px; font-weight: 700; text-align: center; cursor: pointer; }
  .choose:hover { background: var(--pn-3); }
  .choose:focus-within { outline: 2px solid var(--ac); outline-offset: 2px; }
  .choose input { position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; cursor: pointer; }
  .fields { display: grid; grid-template-columns: 1fr 1fr; align-content: start; gap: 14px 12px; }
  .fields label { display: grid; grid-column: 1 / -1; gap: 6px; font-size: 14px; font-weight: 700; }
  .fields .half { grid-column: auto; }
  .fields input { width: 100%; min-width: 0; height: 46px; padding: 0 14px; border: 1px solid var(--line); border-radius: var(--r-md); background: var(--pn); color: var(--tx); font: inherit; font-size: 15px; font-weight: 500; }
  .fields input:focus { outline: none; border-color: var(--ac); box-shadow: 0 0 0 1px var(--ac); }
  .hint, .error { grid-column: 1 / -1; margin: 0; font-size: 13px; font-weight: 500; line-height: 1.5; color: var(--mu); }
  .error { color: var(--err); font-weight: 600; }
  footer { display: flex; flex: none; flex-wrap: wrap; justify-content: flex-end; gap: 10px; padding: 14px 24px; border-top: 1px solid var(--line); }
  footer button { min-height: 44px; padding: 0 20px; border: 0; border-radius: var(--r-md); font: inherit; font-size: 15px; font-weight: 700; cursor: pointer; }
  .secondary { background: var(--pn-2); color: var(--tx); }
  .primary { background: var(--btn); color: var(--btn-tx); }
  .plain { min-height: 40px; padding: 0 10px; border: 0; border-radius: var(--r-sm); background: none; color: var(--mu); font: inherit; font-size: 14px; font-weight: 600; cursor: pointer; }
  .plain:hover { color: var(--tx); }
  footer .plain { margin-right: auto; padding: 0; }
  button:disabled { opacity: 0.5; cursor: default; }
  @media (max-width: 600px) {
    .body { grid-template-columns: minmax(0, 1fr); gap: 20px; }
    .art { width: 140px; height: 140px; }
    .choose { width: auto; padding: 0 18px; }
    .fields input { font-size: 16px; }
    footer .plain { flex-basis: 100%; }
    footer .secondary, footer .primary { flex: 1; }
  }
</style>
