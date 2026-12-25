<script lang="ts">
  import {onMount, tick, untrack} from 'svelte';
  import {goto} from '$app/navigation';
  import {resolve} from '$app/paths';
  import {page} from '$app/state';
  import Navbar from '../../lib/ui/Navbar.svelte';
  import Icon, {type IconName} from '../../lib/ui/Icon.svelte';
  import {playlistRequest, type Playlist} from '../../lib/music/playlists';
  import {accessibleLibraries, loadLibraries} from '../../lib/catalog/libraries';
  import {imagePreviewUrl} from '../../lib/catalog/image-url';
  import Menu from '../../lib/ui/Menu.svelte';
  import MenuItem from '../../lib/ui/MenuItem.svelte';
  import MusicLinks from '../../lib/music/MusicLinks.svelte';
  import {playMusic, type MusicTrack} from '../../lib/music/queue';
  import {t} from '../../lib/i18n';

  interface Person {id: string; name: string}
  interface Entry {kind: 'work' | 'music'; id: string; media: {id: string; title: string; kind?: string; artist?: string; album?: string; albumArtist?: string}}
  interface Detail extends Playlist {entries: Entry[]; shares: Person[]}
  type Tab = 'mine' | 'shared' | 'public' | 'collections';

  let lists = $state<Playlist[]>([]), selected = $state<Detail | null>(null), tab = $state<Tab>('mine');
  let name = $state(''), error = $state(''), notice = $state(''), busy = $state(false);
  let editName = $state(''), visibility = $state('private'), shares = $state<Person[]>([]), people = $state<Person[]>([]), personQuery = $state('');
  let query = $state(''), results = $state<Entry[]>([]), searching = $state(false), searched = $state(false);
  let peopleSearching = $state(false), peopleSearched = $state(false), policy = $state({allowPublic: false, allowSharing: false});
  /** Covers and size of each playlist, read once its card is on screen. */
  let previews = $state<Record<string, {covers: string[]; count: number}>>({});
  let loaded = $state(false), creating = $state(false), createMenu = $state<Menu>(), entryMenu = $state<Menu>(), entryMenuOpen = $state(false), menuIndex = $state(0);
  let nextPanel: 'add' | null = null, searchTimer: ReturnType<typeof setTimeout> | undefined;
  let panel = $state<'add' | 'settings' | null>(null), detailHeading = $state<HTMLHeadingElement | null>(null);
  let generation = 0, searchGeneration = 0, searchController: AbortController | undefined, peopleController: AbortController | undefined;

  // Music is only offered to accounts that can reach a music library.
  const musicAccess = $derived($accessibleLibraries.some(library => library.kind === 'music'));
  const pageSize = 50;
  let entryOffset = $state(0), listOffset = $state(0);
  $effect(() => { void tab; listOffset = 0; });

  const tabs: {id: Tab; label: () => string}[] = [
    {id: 'mine', label: () => $t('my_playlists')},
    {id: 'shared', label: () => $t('shared_with_me')},
    {id: 'public', label: () => $t('public')},
    {id: 'collections', label: () => $t('collections')},
  ];
  const inTab = (list: Playlist, id: Tab) => id === 'collections' ? list.visibility === 'collection' && !list.favorites
    : id === 'mine' ? list.owned || list.favorites === true
    : id === 'public' ? list.visibility === 'public' && !list.owned
    : !list.owned && list.visibility === 'shared';
  const visible = $derived(lists.filter(list => inTab(list, tab)));
  // Only the categories that hold something: an empty tab is a dead end.
  const shownTabs = $derived(tabs.filter(item => item.id === 'mine' || item.id === tab || lists.some(list => inTab(list, item.id))));
  const openId = $derived(page.url.searchParams.get('id') ?? '');
  $effect(() => {
    const id = openId;
    untrack(() => {
      if (id) void show(id, true);
      else { generation++; selected = null; panel = null; }
    });
  });
  const songs = $derived(selected?.entries.filter(entry => entry.kind === 'music').map(entry => entry.media as MusicTrack) ?? []);
  const cover = $derived(selected ? previews[selected.id]?.covers ?? [] : []);

  const listName = (list: {name: string; systemKey?: string}) => list.systemKey === 'favorites-film' ? $t('playlists_favorite_films')
    : list.systemKey === 'favorites-series' ? $t('playlists_favorite_series')
    : list.systemKey === 'favorites-music' ? $t('playlists_favorite_tracks') : list.name;
  const listIcon = (list: Playlist): IconName => list.favorites ? 'heart' : list.visibility === 'collection' ? 'sparkles' : list.visibility === 'shared' ? 'users' : list.visibility === 'public' ? 'globe' : 'playlist';
  const listKind = (list: Playlist) => list.visibility === 'collection' ? $t('automatic_collection') : list.visibility === 'private' ? $t('private')
    : list.visibility === 'shared' ? $t('by_invitation') : $t('public_on_the_server');
  // A stable hue per playlist gives each one a recognisable cover without any artwork.
  const hue = (id: string) => [...id].reduce((sum, char) => (sum * 31 + char.charCodeAt(0)) % 360, 7);
  function image(entry: Entry): string {
    return imagePreviewUrl(entry.kind === 'music' ? `/api/v1/music/tracks/${encodeURIComponent(entry.id)}/cover` : `/api/v1/works/${encodeURIComponent(entry.id)}/poster`, 320);
  }
  const subtitle = (entry: Entry) => entry.kind === 'music' ? `${entry.media.artist ?? ''} · ${entry.media.album || $t('playlist_unknown_album')}`
    : entry.media.kind === 'series' ? $t('kind_series') : $t('kind_movie');
  const hideBroken = (event: Event) => { (event.currentTarget as HTMLImageElement).hidden = true; };

  async function load() {
    const [data, flags] = await Promise.all([playlistRequest<{lists: Playlist[]}>('/api/v1/lists'), playlistRequest<typeof policy>('/api/v1/playlists/policy')]);
    lists = data.lists;
    policy = flags;
    loaded = true;
  }
  async function show(id: string, focus = false) {
    if (selected?.id !== id) { entryOffset = 0; panel = nextPanel; nextPanel = null; results = []; query = ''; searched = false; }
    const current = ++generation;
    error = '';
    try {
      const detail = await playlistRequest<Detail>(`/api/v1/lists/${encodeURIComponent(id)}?compact=true`);
      if (current !== generation) return;
      selected = detail;
      previews[id] = summary(detail);
      entryOffset = Math.min(entryOffset, Math.max(0, Math.floor((detail.entries.length - 1) / pageSize) * pageSize));
      editName = detail.name;
      visibility = detail.visibility;
      shares = detail.shares;
      notice = '';
      if (focus) { await tick(); detailHeading?.focus(); window.scrollTo({top: 0}); }
    } catch (cause) {
      if (current === generation) { selected = null; error = (cause as Error).message; }
    }
  }
  /** One cover per album or title: four songs of the same album would repeat the same picture. */
  function covers(entries: Entry[]): string[] {
    const seen: string[] = [], pictures: string[] = [];
    for (const entry of entries) {
      const key = entry.kind === 'music' && entry.media.album ? `${entry.media.albumArtist ?? entry.media.artist}|${entry.media.album}` : entry.id;
      if (seen.includes(key)) continue;
      seen.push(key);
      if (pictures.push(image(entry)) === 4) break;
    }
    return pictures;
  }
  const summary = (detail: Detail) => ({covers: covers(detail.entries), count: detail.entries.length});
  /** A picture that does not load leaves its place to the next ones. */
  const dropCover = (id: string, src: string) => { if (previews[id]) previews[id].covers = previews[id].covers.filter(item => item !== src); };
  /** Reads a card's covers the first time it is seen; without them the card keeps its colour. */
  function preview(id: string) {
    return (node: HTMLElement) => {
      if (untrack(() => previews[id])) return;
      const observer = new IntersectionObserver(([entry]) => {
        if (!entry.isIntersecting) return;
        observer.disconnect();
        void playlistRequest<Detail>(`/api/v1/lists/${encodeURIComponent(id)}?compact=true`).then(detail => { previews[id] = summary(detail); }).catch(() => {});
      }, {rootMargin: '200px'});
      observer.observe(node);
      return () => observer.disconnect();
    };
  }
  async function action(operation: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = '';
    try { await operation(); await load(); } catch (cause) { error = (cause as Error).message; } finally { busy = false; }
  }
  async function create(event: SubmitEvent) {
    event.preventDefault();
    await action(async () => {
      const item = await playlistRequest<{id: string}>('/api/v1/lists', 'POST', {name});
      name = '';
      tab = 'mine';
      nextPanel = 'add';
      createMenu?.hide();
      await goto(resolve(`lists/?id=${encodeURIComponent(item.id)}`));
    });
  }
  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!selected) return;
    const id = selected.id;
    await action(async () => {
      await playlistRequest(`/api/v1/playlists/${id}/settings`, 'PUT', {name: editName, visibility, userIds: shares.map(user => user.id)});
      await show(id);
      notice = $t('playlist_saved');
    });
  }
  function typed() {
    clearTimeout(searchTimer);
    if (query.trim().length < 2) { searchController?.abort(); searchGeneration++; results = []; searched = false; searching = false; return; }
    searchTimer = setTimeout(() => void search(), 250);
  }
  async function search(event?: SubmitEvent) {
    event?.preventDefault();
    clearTimeout(searchTimer);
    if (!query.trim()) return;
    searchController?.abort();
    const currentController = new AbortController();
    searchController = currentController;
    const current = ++searchGeneration;
    searching = true;
    searched = false;
    error = '';
    try {
      const [works, music] = await Promise.all([
        playlistRequest<{items: Entry['media'][]}>('/api/v1/catalog?' + new URLSearchParams({q: query, limit: '12'}), 'GET', undefined, currentController.signal),
        musicAccess ? playlistRequest<{items: MusicTrack[]}>('/api/v1/music?' + new URLSearchParams({q: query, limit: '12'}), 'GET', undefined, currentController.signal) : Promise.resolve({items: [] as MusicTrack[]}),
      ]);
      if (current === searchGeneration && !currentController.signal.aborted) {
        results = [...works.items.map(media => ({kind: 'work' as const, id: media.id, media})), ...music.items.map(media => ({kind: 'music' as const, id: media.id, media}))];
        searched = true;
      }
    } catch (cause) {
      if (current === searchGeneration && !currentController.signal.aborted) error = (cause as Error).message;
    } finally {
      if (current === searchGeneration) searching = false;
    }
  }
  async function findPeople(event: SubmitEvent) {
    event.preventDefault();
    peopleController?.abort();
    const currentController = new AbortController();
    peopleController = currentController;
    peopleSearching = true;
    peopleSearched = false;
    try {
      people = (await playlistRequest<{users: Person[]}>('/api/v1/playlists/recipients?q=' + encodeURIComponent(personQuery), 'GET', undefined, currentController.signal)).users;
      if (!currentController.signal.aborted) peopleSearched = true;
    } catch (cause) {
      if (!currentController.signal.aborted) error = (cause as Error).message;
    } finally {
      if (peopleController === currentController) peopleSearching = false;
    }
  }
  const entryUrl = (id: string, entry: Entry) => `/api/v1/${entry.kind === 'music' ? 'playlists' : 'lists'}/${id}/${entry.kind === 'music' ? 'music' : 'items'}/${encodeURIComponent(entry.id)}`;
  async function add(entry: Entry) {
    if (!selected) return;
    const id = selected.id;
    await action(async () => { await playlistRequest(entryUrl(id, entry), 'PUT'); await show(id); });
  }
  async function remove(entry: Entry) {
    if (!selected) return;
    const id = selected.id;
    await action(async () => { await playlistRequest(entryUrl(id, entry), 'DELETE'); await show(id); });
  }
  async function move(index: number, delta: number) {
    if (!selected) return;
    const id = selected.id;
    const entries = [...selected.entries];
    [entries[index], entries[index + delta]] = [entries[index + delta], entries[index]];
    await action(async () => { await playlistRequest(`/api/v1/playlists/${id}/order`, 'PUT', entries.map(({kind, id}) => ({kind, id}))); await show(id); });
  }
  function openEntry(entry: Entry) {
    if (entry.kind === 'music') playMusic(songs, songs.findIndex(track => track.id === entry.id));
    else void goto(resolve(`${entry.media.kind === 'series' ? 'series' : 'films'}/?work=${encodeURIComponent(entry.id)}` as `films/?${string}`));
  }
  const togglePanel = (next: 'add' | 'settings') => { panel = panel === next ? null : next; };

  onMount(() => {
    void loadLibraries().catch(() => {});
    void load().catch(cause => error = cause.message);
    return () => { clearTimeout(searchTimer); generation++; searchGeneration++; searchController?.abort(); peopleController?.abort(); };
  });
</script>

<svelte:head><title>{$t('playlists')}</title></svelte:head>
<Navbar section="lists" />
{#snippet createForm()}
  <form class="create" onsubmit={create}>
    <label>{$t('name')}<input required maxlength="100" placeholder={$t('playlist_name_placeholder')} bind:value={name} /></label>
    <button class="primary" disabled={busy || !name.trim()}>{$t('create')}</button>
  </form>
{/snippet}

<main>
  {#if !openId}
    <header class="page-head">
      <h1>{$t('playlists')}</h1>
      {#if shownTabs.length > 1}
        <div class="tabs" role="group" aria-label={$t('playlists')}>
          {#each shownTabs as item (item.id)}
            <button aria-pressed={tab === item.id} onclick={() => tab = item.id}>{item.label()}</button>
          {/each}
        </div>
      {/if}
      <button class="new" aria-haspopup="dialog" aria-expanded={creating} onclick={event => createMenu?.toggle(event.currentTarget)}><Icon name="plus" size={18} />{$t('catalog_new_playlist')}</button>
      <Menu bind:this={createMenu} bind:open={creating} panel label={$t('catalog_new_playlist')} width={340}>{@render createForm()}</Menu>
    </header>
  {/if}

  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if notice}<p class="notice" role="status">{notice}</p>{/if}

  {#if !openId}
    <ul class="cards">
      {#each visible.slice(listOffset, listOffset + pageSize) as list (list.id)}
        {@const known = previews[list.id]}
        <li {@attach preview(list.id)}>
          <a class="card" data-list={list.id} href={resolve(`lists/?id=${encodeURIComponent(list.id)}`)}>
            <span class="tile" class:quad={(known?.covers.length ?? 0) >= 4} style:--hue={hue(list.id)} aria-hidden="true">
              <span class="tile-icon"><Icon name={listIcon(list)} size={44} /></span>
              {#each known ? known.covers.length >= 4 ? known.covers : known.covers.slice(0, 1) : [] as src (src)}<img {src} alt="" loading="lazy" decoding="async" onerror={() => dropCover(list.id, src)} />{/each}
            </span>
            <strong>{listName(list)}</strong>
            <small>{known ? `${$t('playlist_items', {count: known.count})} · ` : ''}{listKind(list)}</small>
          </a>
        </li>
      {/each}
    </ul>
    {#if loaded && !visible.length}
      <div class="empty">
        <span aria-hidden="true"><Icon name="playlist" size={30} /></span>
        <h2>{lists.length && tab !== 'mine' ? $t('no_playlists_in_this_category') : $t('playlists_empty_title')}</h2>
        <p>{$t('playlists_empty_hint')}</p>
      </div>
    {/if}
    {#if visible.length > pageSize}
      <nav class="pagination" aria-label={$t('playlist_pagination')}>
        <button disabled={listOffset === 0} onclick={() => listOffset = Math.max(0, listOffset - pageSize)}>{$t('catalog_previous')}</button>
        <span>{listOffset + 1}–{Math.min(listOffset + pageSize, visible.length)} / {visible.length}</span>
        <button disabled={listOffset + pageSize >= visible.length} onclick={() => listOffset += pageSize}>{$t('catalog_next')}</button>
      </nav>
    {/if}
  {:else}
    <section class="detail">
      {#if selected}
        <a class="back" href={resolve('lists/')}><Icon name="back" size={18} />{$t('playlists_all')}</a>
        <div class="hero" style:--hue={hue(selected.id)}>
          <div class="mosaic" class:single={cover.length < 4} aria-hidden="true">
            <span class="mosaic-fallback"><Icon name={listIcon(selected)} size={40} /></span>
            {#each cover.length < 4 ? cover.slice(0, 1) : cover as src (src)}
              <img {src} alt="" loading="lazy" decoding="async" onerror={() => dropCover(selected!.id, src)} />
            {/each}
          </div>
          <div class="hero-text">
            {#if !selected.owned}<span class="badge">{$t('read_only')}</span>{/if}
            <h1 tabindex="-1" bind:this={detailHeading}>{listName(selected)}</h1>
            <p>{$t('playlist_items', {count: selected.entries.length})} · {listKind(selected)}</p>
            <div class="hero-actions">
              {#if songs.length && musicAccess}
                <button class="primary" disabled={busy} onclick={() => playMusic(songs)}><Icon name="play" size={18} />{$t('play_the_music_tracks')}</button>
              {/if}
              {#if selected.owned}
                <button aria-expanded={panel === 'add'} onclick={() => togglePanel('add')}><Icon name="plus" size={18} />{$t('add_media')}</button>
                <button aria-expanded={panel === 'settings'} onclick={() => togglePanel('settings')}><Icon name="settings" size={18} />{$t('name_and_sharing')}</button>
              {/if}
            </div>
          </div>
        </div>

        {#if selected.owned && panel === 'add'}
          <div class="panel">
            <form class="search" onsubmit={search}>
              <label>
                <span class="sr-only">{$t('add_media')}</span>
                <input type="search" bind:value={query} oninput={typed} maxlength="256" autocomplete="off" placeholder={musicAccess ? $t('title_artist_film_or_series') : $t('title_film_or_series')} />
              </label>
              <button type="button" onclick={() => panel = null}>{$t('playlist_done_adding')}</button>
            </form>
            {#if results.length}
              <ul class="results">
                {#each results as entry (`${entry.kind}:${entry.id}`)}
                  {@const present = selected.entries.some(item => item.kind === entry.kind && item.id === entry.id)}
                  <li>
                    <span class="thumb" class:square={entry.kind === 'music'}><img src={image(entry)} alt="" loading="lazy" decoding="async" onerror={hideBroken} /></span>
                    <span class="entry-text"><strong>{entry.media.title}</strong><small>{entry.kind === 'music' ? $t('music') : entry.media.kind === 'series' ? $t('kind_series') : $t('kind_movie')}</small></span>
                    <button class="icon" disabled={busy || present} onclick={() => add(entry)} aria-label={`${$t('sched_add')} ${entry.media.title}`}>
                      <Icon name={present ? 'check' : 'plus'} size={18} />
                    </button>
                  </li>
                {/each}
              </ul>
            {:else if searching}
              <p role="status">{$t('searching')}</p>
            {:else if searched}
              <p>{$t('no_results')}</p>
            {/if}
          </div>
        {/if}

        {#if selected.owned && panel === 'settings'}
          <div class="panel settings">
            <form onsubmit={save}>
              <label>{$t('name')}<input bind:value={editName} maxlength="100" required /></label>
              <div class="field">
                <label for="playlist-visibility">{$t('visibility')}</label>
                <select id="playlist-visibility" bind:value={visibility}>
                  <option value="private">{$t('private')}</option>
                  <option value="shared" disabled={!policy.allowSharing}>{$t('shared_with_people')}</option>
                  <option value="public" disabled={!policy.allowPublic}>{$t('public_on_this_server')}</option>
                </select>
              </div>
              <p class="hint">{$t('sharing_grants_no_extra_rights_on')}</p>
              {#if !policy.allowSharing && !policy.allowPublic}<p class="hint">{$t('sharing_is_disabled_by_the_administrator')}</p>{/if}
              <button class="primary" disabled={busy}>{$t('save')}</button>
            </form>
            {#if visibility === 'shared' && policy.allowSharing}
              <form class="inline" onsubmit={findPeople}>
                <label>{$t('search_for_a_person')}<input bind:value={personQuery} minlength="2" maxlength="100" required /></label>
                <button disabled={busy || peopleSearching}>{peopleSearching ? $t('searching') : $t('filter_extensions')}</button>
              </form>
              <div class="people">
                {#each shares as person (person.id)}
                  <button class="chip on" onclick={() => shares = shares.filter(item => item.id !== person.id)}>{person.name} <Icon name="close" size={14} /></button>
                {/each}
                {#each people.filter(person => !shares.some(item => item.id === person.id)) as person (person.id)}
                  <button class="chip" onclick={() => shares = [...shares, person]}>+ {person.name}</button>
                {/each}
              </div>
              {#if peopleSearched && !peopleSearching && !people.length}<p>{$t('no_results')}</p>{/if}
            {/if}
            {#if selected.visibility !== 'private'}
              <label class="link">{$t('playlist_link')}
                <input readonly value={new URL(resolve(`lists/?id=${selected.id}`), page.url.origin).href} onclick={event => event.currentTarget.select()} />
              </label>
              <p class="hint">{$t('sign_in_required_only_authorised_people')}</p>
            {/if}
            <details class="delete">
              <summary><Icon name="trash" size={16} />{$t('delete_the_playlist')}</summary>
              <p>{$t('the_media_will_be_kept')}</p>
              <button disabled={busy} onclick={() => action(async () => { await playlistRequest(`/api/v1/lists/${selected!.id}`, 'DELETE'); await goto(resolve('lists/')); })}>{$t('confirm_deletion')}</button>
            </details>
          </div>
        {/if}

        <ol class="entries">
          {#each selected.entries.slice(entryOffset, entryOffset + pageSize) as entry, pageIndex (`${entry.kind}:${entry.id}`)}
            {@const index = entryOffset + pageIndex}
            {@const title = entry.media.title}
            <li>
              <button class="hit" onclick={() => openEntry(entry)} aria-label={entry.kind === 'music' ? $t('play_title', {title}) : `${$t('catalog_open')} ${title}`}></button>
              <span class="number">{index + 1}</span>
              <span class="thumb" class:square={entry.kind === 'music'}><img src={image(entry)} alt="" loading="lazy" decoding="async" onerror={hideBroken} /></span>
              <span class="entry-text"><strong>{title}</strong><small>{#if entry.kind === 'music' && musicAccess}<MusicLinks track={entry.media} />{:else}{subtitle(entry)}{/if}</small></span>
              <button class="icon" aria-haspopup="menu" aria-expanded={entryMenuOpen && menuIndex === index} aria-label={$t('track_options', {title})} onclick={event => { menuIndex = index; entryMenu?.toggle(event.currentTarget); }}><Icon name="more" size={20} /></button>
            </li>
          {/each}
        </ol>
        <Menu bind:this={entryMenu} bind:open={entryMenuOpen} label={$t('more_actions')} title={selected.entries[menuIndex]?.media.title} width={250}>
          {@const entry = selected.entries[menuIndex]}
          {#if entry}
            <MenuItem icon={entry.kind === 'music' ? 'play' : 'info'} onclick={() => openEntry(entry)}>{$t(entry.kind === 'music' ? 'play_action' : 'open_the_page')}</MenuItem>
            {#if selected.owned}
              <hr />
              <MenuItem icon="chevron-up" disabled={busy || menuIndex === 0} onclick={() => move(menuIndex, -1)}>{$t('playlist_move_up')}</MenuItem>
              <MenuItem icon="chevron-down" disabled={busy || menuIndex >= selected.entries.length - 1} onclick={() => move(menuIndex, 1)}>{$t('playlist_move_down')}</MenuItem>
              <MenuItem icon="trash" danger disabled={busy} onclick={() => remove(entry)}>{$t('playlist_remove_entry')}</MenuItem>
            {/if}
          {/if}
        </Menu>
        {#if !selected.entries.length && panel !== 'add'}<p class="none">{$t('this_playlist_is_empty_or_its')}</p>{/if}
        {#if selected.entries.length > pageSize}
          <nav class="pagination" aria-label={$t('item_pagination')}>
            <button disabled={busy || entryOffset === 0} onclick={() => entryOffset = Math.max(0, entryOffset - pageSize)}>{$t('previous_page')}</button>
            <span role="status">{$t('range_of_total', {from: entryOffset + 1, to: Math.min(entryOffset + pageSize, selected.entries.length), total: selected.entries.length})}</span>
            <button disabled={busy || entryOffset + pageSize >= selected.entries.length} onclick={() => entryOffset += pageSize}>{$t('next_page')}</button>
          </nav>
        {/if}
      {:else if !error}
        <p class="none" role="status">{$t('loading')}</p>
      {/if}
    </section>
  {/if}
</main>

<style>
  main { width: 100%; max-width: var(--maxw); margin: 0 auto; padding: 20px var(--gutter) 80px; min-width: 0; color: var(--tx); }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  p, small { color: var(--mu); }
  p { margin: 0; font-size: 14px; line-height: 1.55; }

  .page-head { display: flex; align-items: center; gap: 16px 28px; flex-wrap: wrap; }
  .new { margin-left: auto; }
  h1 { margin: 0; font-size: clamp(32px, 4vw, 44px); font-weight: 800; letter-spacing: -0.03em; line-height: 1.08; overflow-wrap: anywhere; }
  h1:focus { outline: none; }
  h2 { margin: 6px 0 4px; font-size: clamp(22px, 2.6vw, 28px); font-weight: 800; letter-spacing: -0.025em; line-height: 1.15; }
  .create { display: grid; gap: 14px; }

  input, select { width: 100%; box-sizing: border-box; height: 46px; padding: 0 14px; border: 1px solid transparent; border-radius: var(--r-sm); background: var(--pn); color: var(--tx); font: inherit; font-size: 15px; font-weight: 500; transition: border-color var(--t-fast) ease, background-color var(--t-fast) ease; }
  input:hover, select:hover { background: var(--pn-2); }
  input:focus, select:focus { outline: none; border-color: var(--ac); background: var(--bg-3); }
  label { display: flex; flex-direction: column; gap: 8px; font-size: 14px; font-weight: 700; color: var(--tx); }
  .field { display: grid; gap: 8px; }

  button { display: inline-flex; align-items: center; justify-content: center; gap: 8px; box-sizing: border-box; min-height: 44px; padding: 0 16px; border: 0; border-radius: var(--r-md); background: var(--pn-2); color: var(--tx); font: inherit; font-size: 14px; font-weight: 700; text-decoration: none; cursor: pointer; transition: background-color var(--t-fast) ease, opacity var(--t-fast) ease, transform var(--t-fast) var(--ease); }
  button:hover:not(:disabled) { background: var(--pn-3); }
  button:active:not(:disabled) { transform: scale(0.97); }
  button:disabled { opacity: 0.45; cursor: default; }
  button:focus-visible, a:focus-visible, summary:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .primary, .primary:hover:not(:disabled) { background: var(--btn); color: var(--btn-tx); }
  .primary:hover:not(:disabled) { opacity: 0.9; }
  .icon { width: 40px; min-width: 40px; min-height: 40px; padding: 0; border-radius: var(--r-sm); background: transparent; color: var(--mu); }
  .icon:hover:not(:disabled) { color: var(--tx); }

  .alert, .notice { margin-top: 20px; padding: 12px 14px; border-radius: var(--r-sm); font-weight: 600; }
  .alert { background: var(--err-soft); color: var(--err); }
  .notice { background: var(--ok-soft); color: var(--ok); }

  .tabs { display: flex; max-width: 100%; overflow-x: auto; scrollbar-width: none; gap: 4px; padding: 4px; border-radius: var(--r-md); background: var(--pn); }
  .tabs button { flex: 0 0 auto; min-height: 38px; padding: 0 16px; border-radius: var(--r-sm); background: transparent; color: var(--mu); font-size: 14px; font-weight: 700; white-space: nowrap; }
  .tabs button:hover:not(:disabled) { background: var(--pn-2); color: var(--tx); }
  .tabs button[aria-pressed='true'] { background: var(--tx); color: var(--bg); }

  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 28px 20px; margin: 28px 0 0; padding: 0; list-style: none; }
  .cards li { min-width: 0; }
  .card { display: block; color: var(--tx); text-decoration: none; }
  .card:focus-visible { outline: none; }
  .card:focus-visible .tile { outline: 2px solid var(--ac); outline-offset: 3px; }
  .tile { position: relative; display: grid; aspect-ratio: 1; margin-bottom: 12px; border-radius: var(--r-md); overflow: hidden; color: rgb(255 255 255 / 0.92); background: linear-gradient(135deg, hsl(var(--hue) 62% 46%), hsl(calc(var(--hue) + 48) 58% 28%)); box-shadow: var(--shadow-card); transition: transform var(--t-med) var(--ease), box-shadow var(--t-med) ease; }
  .tile.quad { grid-template-columns: 1fr 1fr; grid-template-rows: 1fr 1fr; }
  .tile-icon { position: absolute; inset: 0; display: grid; place-items: center; }
  .tile img { position: relative; width: 100%; height: 100%; min-height: 0; object-fit: cover; }
  @media (hover: hover) { .card:hover .tile { transform: translateY(-4px); box-shadow: var(--shadow); } }
  .card strong, .card small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .card strong { font-size: 15px; font-weight: 700; }
  .card small { margin-top: 2px; font-size: 13px; font-weight: 500; }
  .entry-text small { display: block; margin-top: 2px; font-size: 13px; font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .none { padding: 16px 10px; color: var(--mu); font-size: 14px; }
  .detail > .none { padding: 24px 28px; }

  .back { display: inline-flex; align-items: center; gap: 8px; min-height: 44px; margin-bottom: 8px; color: var(--mu); font-size: 14px; font-weight: 700; }
  .back:hover { color: var(--tx); }
  .hero { display: flex; align-items: flex-end; gap: 28px; padding: 28px; border-radius: var(--r-xl); background: linear-gradient(120deg, hsl(var(--hue) 50% 40% / 0.38), hsl(var(--hue) 50% 40% / 0.08)); }
  .mosaic { position: relative; display: grid; grid-template-columns: 1fr 1fr; flex: none; width: 208px; aspect-ratio: 1; border-radius: var(--r-md); overflow: hidden; background: linear-gradient(135deg, hsl(var(--hue) 62% 46%), hsl(calc(var(--hue) + 48) 58% 28%)); box-shadow: 0 18px 40px rgb(0 0 0 / 0.35); }
  .mosaic.single { grid-template-columns: 1fr; }
  .mosaic img { position: relative; width: 100%; height: 100%; object-fit: cover; }
  .mosaic-fallback { position: absolute; inset: 0; display: grid; place-items: center; color: rgb(255 255 255 / 0.9); }
  .hero-text { min-width: 0; }
  .badge { display: inline-flex; align-items: center; height: 24px; padding: 0 10px; border-radius: var(--r-pill); background: var(--pn-2); color: var(--tx); font-size: 12px; font-weight: 700; }
  .hero-actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 16px; }
  .hero-actions button[aria-expanded='true'] { background: var(--ac-soft); color: var(--ac); }

  .panel { display: grid; gap: 14px; margin: 16px 0 0; padding: 20px; border-radius: var(--r-md); background: var(--pn); }
  .search, .inline { display: flex; gap: 8px; align-items: end; flex-wrap: wrap; }
  .search label, .inline label { flex: 1; min-width: min(220px, 100%); }
  .settings form:first-child { display: grid; grid-template-columns: 1fr 1fr; gap: 14px; align-items: end; }
  .settings form:first-child .hint, .settings form:first-child button { grid-column: 1 / -1; justify-self: start; }
  .hint { font-size: 13px; }
  .link input { font-family: var(--font-mono); font-size: 13px; }
  .people { display: flex; gap: 8px; flex-wrap: wrap; }
  .people:empty { display: none; }
  .chip { min-height: 36px; padding: 0 14px; border-radius: var(--r-pill); background: var(--pn-2); font-size: 14px; font-weight: 600; }
  .chip.on { background: var(--ac-soft); color: var(--ac); }
  .delete { padding-top: 12px; border-top: 1px solid var(--line); }
  .delete summary { display: inline-flex; align-items: center; gap: 8px; min-height: 40px; color: var(--err); font-size: 14px; font-weight: 700; cursor: pointer; }
  .delete p { margin: 4px 0 12px; }
  .delete button { background: var(--err-soft); color: var(--err); }

  .results, .entries { margin: 0; padding: 0; list-style: none; }
  .results { max-height: 320px; overflow-y: auto; overscroll-behavior: contain; border-radius: var(--r-sm); }
  .results li, .entries li { position: relative; display: flex; align-items: center; gap: 14px; min-height: 64px; padding: 6px 8px; border-radius: var(--r-sm); }
  .results li:hover, .entries li:hover { background: var(--pn); }
  .entries { padding: 16px 0; }
  .entries li > * { position: relative; }
  .entries li > span { pointer-events: none; }
  .entries li :global(a) { pointer-events: auto; }
  .entries li > .hit { position: absolute; inset: 0; min-height: 0; padding: 0; border-radius: inherit; background: none; }
  .entries li > .hit:active { transform: none; }
  .number { flex: none; width: 24px; color: var(--mu); font-size: 13px; font-weight: 600; font-variant-numeric: tabular-nums; text-align: center; }
  .thumb { position: relative; flex: none; width: 40px; aspect-ratio: 2 / 3; border-radius: var(--r-xs); overflow: hidden; background: var(--pn-2); }
  .thumb.square { aspect-ratio: 1; width: 48px; }
  .thumb img { width: 100%; height: 100%; object-fit: cover; }
  .entry-text { flex: 1; min-width: 0; }
  .entry-text strong { display: block; font-size: 15px; font-weight: 700; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .pagination { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px; margin-top: 12px; font-size: 14px; }
  .pagination span { color: var(--mu); font-weight: 600; font-variant-numeric: tabular-nums; }

  .empty { display: flex; flex-direction: column; align-items: center; gap: 8px; max-width: 60ch; margin: 0 auto; padding: 80px 24px; text-align: center; }
  .empty { grid-column: 1 / -1; }
  .empty > span { display: grid; place-items: center; width: 72px; height: 72px; margin-bottom: 8px; border-radius: var(--r-lg); background: var(--ac-soft); color: var(--ac); }

  @media (max-width: 640px) {
    main { padding-top: 12px; padding-bottom: calc(92px + env(safe-area-inset-bottom, 0px)); }
    .page-head { gap: 14px; }
    .page-head h1 { flex: 1; }
    .page-head .tabs { order: 3; width: 100%; }
    .cards { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 22px 14px; margin-top: 20px; }
    .hero { flex-direction: column; align-items: center; gap: 16px; padding: 24px 18px; text-align: center; }
    .mosaic { width: min(220px, 62vw); }
    .hero-actions { justify-content: center; }
    .hero-actions button { flex: 1 1 auto; }
    .panel { padding: 16px; }
    .settings form:first-child { grid-template-columns: 1fr; }
    .entries li { gap: 12px; padding: 6px 0; }
    .number { display: none; }
  }
</style>
