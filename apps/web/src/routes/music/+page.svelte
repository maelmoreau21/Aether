<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { afterNavigate, goto } from '$app/navigation';
  import { resolve } from '$app/paths';
  import { navigating, page } from '$app/state';
  import { DEFAULT_NAME } from '../../lib/config/brand';
  import AlbumView from '../../lib/music/AlbumView.svelte';
  import ArtistView from '../../lib/music/ArtistView.svelte';
  import { drawAgain, musicList, randomTracks, visitSeed, whenNear } from '../../lib/music/library.svelte';
  import { musicPath, type MusicView } from '../../lib/music/links';
  import MusicGrid from '../../lib/music/MusicGrid.svelte';
  import MusicState from '../../lib/music/MusicState.svelte';
  import OnlineResults from '../../lib/music/OnlineResults.svelte';
  import { playMusic, shuffleTracks } from '../../lib/music/queue';
  import TrackList from '../../lib/music/TrackList.svelte';
  import Icon from '../../lib/ui/Icon.svelte';
  import Navbar from '../../lib/ui/Navbar.svelte';
  import { t, type TranslationKey } from '../../lib/i18n';

  // The address holds the whole state: Back returns to the same list, at the same place.
  const params = $derived(page.url.searchParams);
  const library = $derived(params.get('library') || undefined);
  const album = $derived(params.get('album') || undefined);
  const artist = $derived(params.get('artist') || undefined);
  const q = $derived(params.get('q')?.trim() ?? '');
  const view = $derived.by<MusicView>(() => { const value = params.get('view'); return value === 'artists' || value === 'tracks' || value === 'favorites' ? value : 'albums'; });
  const browsing = $derived(!album && !artist);

  const tabs: readonly { view: MusicView; label: TranslationKey }[] = [
    { view: 'albums', label: 'music_albums' }, { view: 'artists', label: 'music_artists' }, { view: 'tracks', label: 'music_tracks' }, { view: 'favorites', label: 'music_favorites' }
  ];
  const pageTitle = $derived(album ? [album, artist].filter(Boolean).join(' — ') : artist ?? $t('music'));

  // Entering the music (but not coming back to it) draws the library in a new order.
  if (navigating.type !== 'popstate') drawAgain();
  const seed = $derived(visitSeed());
  const lists = $derived({
    albums: musicList('albums', { library, seed }), artists: musicList('artists', { library, seed }),
    tracks: musicList('tracks', { library, seed }), favorites: musicList('tracks', { library, favorite: 'true' })
  });
  const titles = $derived(view === 'favorites' ? lists.favorites : lists.tracks);
  const list = $derived(lists[view]);
  const found = $derived(q ? { artists: musicList('artists', { q, library }), albums: musicList('albums', { q, library }), tracks: musicList('tracks', { q, library }) } : null);
  $effect(() => {
    if (!browsing) return;
    const wanted = found ? [found.artists, found.albums, found.tracks] : [list];
    untrack(() => { for (const item of wanted) void item.ensure(); });
  });
  const nothingFound = $derived(found && !found.artists.items.length && !found.albums.items.length && !found.tracks.items.length);
  const searchState = $derived(found && {
    ready: found.artists.ready && found.albums.ready && found.tracks.ready,
    loading: found.artists.loading || found.albums.loading || found.tracks.loading,
    failed: found.artists.failed || found.albums.failed || found.tracks.failed,
    more: () => { for (const item of [found.artists, found.albums, found.tracks]) void item.ensure(); }
  });

  /** Titles found online: with some to show, an empty library is not "no result". */
  let online = $state(0);
  let onlinePending = $state(true);

  let query = $state(untrack(() => q));
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => { const current = q; untrack(() => { if (timer === undefined && query.trim() !== current) query = current; }); });
  function search(delay = 250) {
    clearTimeout(timer);
    timer = setTimeout(() => {
      timer = undefined;
      // Typing refines the same history entry; only the first letter adds one.
      if (query.trim() !== q) void goto(resolve(musicPath({ view, library, q: query.trim() })), { replace: q !== '', reset: false });
    }, delay);
  }
  onDestroy(() => clearTimeout(timer));

  let cameFromApp = $state(false);
  afterNavigate(({ from }) => { if (from) cameFromApp = true; });
  function leave(event: MouseEvent) {
    if (!cameFromApp || event.ctrlKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    history.back();
  }

  let drawing = $state(false);
  async function shuffleTitles() {
    drawing = true;
    try { shuffleTracks(await (view === 'favorites' ? lists.favorites.all() : randomTracks(library, lists.tracks.total))); } catch { /* The list on screen already reports an unreachable server. */ }
    finally { drawing = false; }
  }
</script>

<svelte:head><title>{pageTitle} · {DEFAULT_NAME}</title></svelte:head>
<Navbar section="music" />
<main>
  {#if !browsing}
    <a class="back" href={resolve(musicPath({ view: album ? 'albums' : 'artists', library }))} onclick={leave}><Icon name="chevron-left" size={20} />{$t('back')}</a>
    {#if album}<AlbumView {album} {artist} {library} />{:else if artist}<ArtistView {artist} {library} />{/if}
  {:else}
    <header>
      <h1>{$t('music')}</h1>
      <nav aria-label={$t('music_presentation')}>
        {#each tabs as tab (tab.view)}<a href={resolve(musicPath({ view: tab.view, library }))} aria-current={!q && view === tab.view ? 'page' : undefined}>{$t(tab.label)}</a>{/each}
      </nav>
      <form role="search" onsubmit={event => { event.preventDefault(); search(0); }}>
        <Icon name="search" size={18} />
        <input type="search" bind:value={query} oninput={() => search()} maxlength="256" aria-label={$t('music_search_label')} placeholder={$t('music_search_placeholder')} />
      </form>
    </header>

    {#if found && searchState}
      {#if nothingFound}{#if !online || searchState.failed || !searchState.ready}<MusicState list={{ ...searchState, loading: searchState.loading || onlinePending }} searching />{/if}
      {:else}
        {#if found.artists.items.length}<section><h2>{$t('music_artists')}</h2><MusicGrid items={found.artists.items.slice(0, 20)} {library} row /></section>{/if}
        {#if found.albums.items.length}<section><h2>{$t('music_albums')}</h2><MusicGrid items={found.albums.items.slice(0, 30)} {library} row /></section>{/if}
        {#if found.tracks.items.length}
          <section>
            <h2>{$t('music_tracks')}</h2>
            <TrackList tracks={found.tracks.items} layout="library" {library} />
            {#if !found.tracks.complete && !found.tracks.failed}{#key found.tracks.items.length}<div use:whenNear={() => void found.tracks.more()}></div>{/key}{/if}
          </section>
        {/if}
      {/if}
      <OnlineResults {q} local={found.tracks.items} partial={Boolean(library)} bind:count={online} bind:pending={onlinePending} />
    {:else if !list.items.length}
      <MusicState {list} shape={view === 'tracks' || view === 'favorites' ? 'rows' : 'covers'} favorites={view === 'favorites'} />
    {:else}
      {#if view === 'tracks' || view === 'favorites'}
        <div class="play-all">
          <button type="button" class="primary" onclick={() => playMusic(titles.items)}><Icon name="play" size={18} />{$t('play_all')}</button>
          <button type="button" disabled={drawing} onclick={shuffleTitles}><Icon name="shuffle" size={18} />{$t('shuffle_all')}</button>
          <span>{$t('track_count', { count: titles.total })}</span>
        </div>
        <TrackList tracks={titles.items} layout="library" {library} />
      {:else}<MusicGrid items={view === 'albums' ? lists.albums.items : lists.artists.items} {library} />{/if}
      {#if list.failed}<MusicState {list} />
      {:else if !list.complete}{#key list.items.length}<div class="more" use:whenNear={() => void list.more()}></div>{/key}{/if}
    {/if}
  {/if}
</main>

<style>
  main { position: relative; isolation: isolate; width: 100%; max-width: var(--maxw); min-height: 70vh; margin: 0 auto; padding: 20px var(--gutter) 80px; }
  header { display: grid; grid-template-columns: auto auto minmax(0, 1fr); align-items: center; gap: 16px 28px; margin-bottom: 28px; }
  h1 { margin: 0; font-size: clamp(30px, 3vw, 42px); font-weight: 800; letter-spacing: -0.03em; line-height: 1.1; overflow-wrap: anywhere; }
  h2 { margin: 0 0 18px; font-size: 22px; font-weight: 800; letter-spacing: -0.02em; }
  section + section, section + :global(.online) { margin-top: 44px; }
  nav { display: inline-flex; gap: 4px; padding: 4px; border-radius: var(--r-pill); background: var(--pn); }
  nav a { display: inline-flex; align-items: center; min-height: 38px; padding: 0 18px; border-radius: var(--r-pill); color: var(--mu); font-size: 14px; font-weight: 700; }
  nav a:not([aria-current]):hover { color: var(--tx); }
  nav [aria-current='page'] { background: var(--tx); color: var(--bg); }
  form { display: flex; align-items: center; gap: 10px; justify-self: end; width: min(340px, 100%); height: 44px; padding: 0 14px; border-radius: var(--r-md); background: var(--pn); color: var(--mu); }
  form:focus-within { background: var(--pn-2); box-shadow: 0 0 0 2px var(--ac); }
  input { flex: 1; min-width: 0; min-height: 0; height: 100%; padding: 0; border: 0; outline: none; box-shadow: none; background: none; color: var(--tx); font: inherit; font-size: 15px; }
  input:focus { box-shadow: none; outline: none; }
  .back { display: inline-flex; align-items: center; gap: 4px; min-height: 44px; margin: -8px 0 12px -6px; padding-right: 10px; color: var(--mu); font-size: 15px; font-weight: 700; }
  .back:hover { color: var(--tx); }
  .play-all { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; margin-bottom: 20px; }
  .play-all button { display: inline-flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 20px; border: 0; border-radius: var(--r-md); background: var(--pn-2); color: var(--tx); font: inherit; font-size: 15px; font-weight: 700; cursor: pointer; }
  .play-all button:hover:not(:disabled) { background: var(--pn-3); }
  .play-all .primary, .play-all .primary:hover:not(:disabled) { background: var(--btn); color: var(--btn-tx); }
  .primary :global(svg) { fill: currentColor; }
  .play-all span { margin-left: 4px; color: var(--mu); font-size: 14px; font-weight: 600; }
  .more { height: 1px; }
  @media (max-width: 900px) {
    header { grid-template-columns: minmax(0, 1fr) auto; }
    form { grid-column: 1 / -1; justify-self: stretch; width: 100%; }
  }
  @media (max-width: 600px) {
    main { padding-top: 12px; }
    header { grid-template-columns: minmax(0, 1fr); margin-bottom: 20px; }
    nav { display: flex; }
    nav a { flex: 1 1 auto; justify-content: center; padding: 0 6px; font-size: 13px; }
    input { font-size: 16px; }
    .play-all button { flex: 1; justify-content: center; }
    .play-all span { flex-basis: 100%; margin: 0; }
  }
</style>
