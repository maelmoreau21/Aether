<script lang="ts">
  import {onMount, tick} from 'svelte';
  import {resolve} from '$app/paths';
  import {page} from '$app/state';
  import Navbar from '../../lib/ui/Navbar.svelte';
  import Icon, {type IconName} from '../../lib/ui/Icon.svelte';
  import {session} from '../../lib/auth/session';
  import {playlistRequest, type Playlist} from '../../lib/music/playlists';
  import {accessibleLibraries, loadLibraries} from '../../lib/catalog/libraries';
  import {imagePreviewUrl} from '../../lib/catalog/image-url';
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
  const visible = $derived(lists.filter(list => tab === 'collections' ? list.visibility === 'collection' && !list.favorites
    : tab === 'mine' ? list.owned || list.favorites === true
    : tab === 'public' ? list.visibility === 'public' && !list.owned
    : !list.owned && list.visibility === 'shared'));
  const songs = $derived(selected?.entries.filter(entry => entry.kind === 'music').map(entry => entry.media as MusicTrack) ?? []);
  const cover = $derived(selected?.entries.slice(0, 4).map(image) ?? []);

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
  }
  async function show(id: string, focus = false) {
    if (selected?.id !== id) { entryOffset = 0; panel = null; results = []; query = ''; searched = false; }
    const current = ++generation;
    error = '';
    try {
      const detail = await playlistRequest<Detail>(`/api/v1/lists/${encodeURIComponent(id)}?compact=true`);
      if (current !== generation) return;
      selected = detail;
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
  function closeDetail() {
    const id = selected?.id;
    generation++;
    selected = null;
    panel = null;
    void tick().then(() => document.querySelector<HTMLButtonElement>(`[data-list="${CSS.escape(id ?? '')}"]`)?.focus());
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
      await show(item.id, true);
      panel = 'add';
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
  async function search(event: SubmitEvent) {
    event.preventDefault();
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
  const togglePanel = (next: 'add' | 'settings') => { panel = panel === next ? null : next; };

  onMount(() => {
    void loadLibraries().catch(() => {});
    void load().then(() => { const id = page.url.searchParams.get('id'); if (id) return show(id); }).catch(cause => error = cause.message);
    return () => { generation++; searchGeneration++; searchController?.abort(); peopleController?.abort(); };
  });
</script>

<svelte:head><title>{$t('playlists')}</title></svelte:head>
<Navbar section="lists" />
<main class:has-selection={selected}>
  <header class="page-head">
    <div>
      <p class="eyebrow">{$t('your_collection')}</p>
      <h1>{$t('playlists')}</h1>
      <p>{musicAccess ? $t('films_series_and_music_gathered_your') : $t('films_and_series_gathered_your')}</p>
    </div>
    <form class="create" onsubmit={create}>
      <label>
        <span class="sr-only">{$t('catalog_new_playlist')}</span>
        <input required maxlength="100" placeholder={$t('an_evening_a_mood')} bind:value={name} />
      </label>
      <button class="primary" disabled={busy || !name.trim()}>{$t('create')}</button>
    </form>
  </header>

  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if notice}<p class="notice" role="status">{notice}</p>{/if}

  <div class="workspace">
    <aside>
      <div class="tabs" role="group" aria-label={$t('playlists')}>
        {#each tabs as item (item.id)}
          <button aria-pressed={tab === item.id} onclick={() => tab = item.id}>{item.label()}</button>
        {/each}
      </div>
      <ul class="cards">
        {#each visible.slice(listOffset, listOffset + pageSize) as list (list.id)}
          <li>
            <button class="card" data-list={list.id} aria-current={selected?.id === list.id ? 'true' : undefined} disabled={busy} onclick={() => show(list.id, true)}>
              <span class="tile" style:--hue={hue(list.id)} aria-hidden="true"><Icon name={listIcon(list)} size={22} /></span>
              <span class="card-text">
                <strong>{listName(list)}</strong>
                <small>{listKind(list)}</small>
              </span>
              <span class="chevron" aria-hidden="true"><Icon name="chevron" size={16} /></span>
            </button>
          </li>
        {:else}
          <li class="none">{$t('no_playlists_in_this_category')}</li>
        {/each}
      </ul>
      {#if visible.length > pageSize}
        <nav class="pagination" aria-label={$t('playlist_pagination')}>
          <button disabled={listOffset === 0} onclick={() => listOffset = Math.max(0, listOffset - pageSize)}>{$t('catalog_previous')}</button>
          <span>{listOffset + 1}–{Math.min(listOffset + pageSize, visible.length)} / {visible.length}</span>
          <button disabled={listOffset + pageSize >= visible.length} onclick={() => listOffset += pageSize}>{$t('catalog_next')}</button>
        </nav>
      {/if}
    </aside>

    <section class="detail">
      {#if selected}
        <button class="back" onclick={closeDetail}><Icon name="back" size={18} />{$t('playlists_all')}</button>
        <div class="hero" style:--hue={hue(selected.id)}>
          <div class="mosaic" class:single={cover.length < 4} aria-hidden="true">
            <span class="mosaic-fallback"><Icon name={listIcon(selected)} size={40} /></span>
            {#each cover.length < 4 ? cover.slice(0, 1) : cover as src (src)}
              <img {src} alt="" loading="lazy" decoding="async" onerror={hideBroken} />
            {/each}
          </div>
          <div class="hero-text">
            <span class="badge">{selected.owned ? $t('your_playlist') : $t('read_only')}</span>
            <h2 tabindex="-1" bind:this={detailHeading}>{listName(selected)}</h2>
            <p>{$t('playlist_items', {count: selected.entries.length})} · {listKind(selected)}</p>
            <div class="hero-actions">
              {#if songs.length && musicAccess}
                <button class="primary" disabled={busy} onclick={() => playMusic(songs)}><Icon name="play" size={18} />{$t('play_the_music_tracks')}</button>
              {/if}
              {#if selected.owned}
                <button aria-expanded={panel === 'add'} onclick={() => togglePanel('add')}><Icon name="search" size={18} />{$t('add_media')}</button>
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
                <input type="search" bind:value={query} required maxlength="256" placeholder={musicAccess ? $t('title_artist_film_or_series') : $t('title_film_or_series')} />
              </label>
              <button disabled={busy || searching}>{searching ? $t('searching') : $t('filter_extensions')}</button>
              <button type="button" class="ghost" onclick={() => panel = null}>{$t('playlist_done_adding')}</button>
            </form>
            {#if searching}
              <p role="status">{$t('searching')}</p>
            {:else if results.length}
              <ul class="results">
                {#each results as entry (`${entry.kind}:${entry.id}`)}
                  {@const present = selected.entries.some(item => item.kind === entry.kind && item.id === entry.id)}
                  <li>
                    <span class="thumb" class:square={entry.kind === 'music'}><img src={image(entry)} alt="" loading="lazy" decoding="async" onerror={hideBroken} /></span>
                    <span class="entry-text"><strong>{entry.media.title}</strong><small>{entry.kind === 'music' ? $t('music') : entry.media.kind === 'series' ? $t('kind_series') : $t('kind_movie')}</small></span>
                    <button class="icon" disabled={busy || present} onclick={() => add(entry)} aria-label={`${$t('sched_add')} ${entry.media.title}`}>
                      <Icon name={present ? 'check' : 'playlist'} size={18} />
                    </button>
                  </li>
                {/each}
              </ul>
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
              <button disabled={busy} onclick={() => action(async () => { await playlistRequest(`/api/v1/lists/${selected!.id}`, 'DELETE'); selected = null; panel = null; })}>{$t('confirm_deletion')}</button>
            </details>
          </div>
        {/if}

        <ol class="entries">
          {#each selected.entries.slice(entryOffset, entryOffset + pageSize) as entry, pageIndex (`${entry.kind}:${entry.id}`)}
            {@const index = entryOffset + pageIndex}
            <li>
              <span class="number">{index + 1}</span>
              <span class="thumb" class:square={entry.kind === 'music'}><img src={image(entry)} alt="" loading="lazy" decoding="async" onerror={hideBroken} /></span>
              <span class="entry-text"><strong>{entry.media.title}</strong><small>{#if entry.kind === 'music' && musicAccess}<MusicLinks track={entry.media} />{:else}{subtitle(entry)}{/if}</small></span>
              <span class="entry-actions">
                {#if entry.kind === 'music'}
                  <button class="icon" onclick={() => playMusic(songs, songs.findIndex(track => track.id === entry.id))} aria-label={$t('play_title', {title: entry.media.title})}><Icon name="play" size={18} /></button>
                {:else}
                  <a class="icon" href={resolve(`${entry.media.kind === 'series' ? 'series' : 'films'}/?work=${encodeURIComponent(entry.id)}`)} aria-label={`${$t('catalog_open')} ${entry.media.title}`}><Icon name="arrow" size={18} /></a>
                {/if}
                {#if selected.owned}
                  <button class="icon" disabled={busy || index === 0} onclick={() => move(index, -1)} aria-label={$t('catalog_move_up', {title: entry.media.title})}><span class="up"><Icon name="chevron" size={16} /></span></button>
                  <button class="icon" disabled={busy || index === selected.entries.length - 1} onclick={() => move(index, 1)} aria-label={$t('catalog_move_down', {title: entry.media.title})}><span class="down"><Icon name="chevron" size={16} /></span></button>
                  <button class="icon danger" disabled={busy} onclick={() => remove(entry)} aria-label={$t('catalog_remove', {title: entry.media.title})}><Icon name="close" size={16} /></button>
                {/if}
              </span>
            </li>
          {/each}
        </ol>
        {#if !selected.entries.length}<p class="none">{$t('this_playlist_is_empty_or_its')}</p>{/if}
        {#if selected.entries.length > pageSize}
          <nav class="pagination" aria-label={$t('item_pagination')}>
            <button disabled={busy || entryOffset === 0} onclick={() => entryOffset = Math.max(0, entryOffset - pageSize)}>{$t('previous_page')}</button>
            <span role="status">{$t('range_of_total', {from: entryOffset + 1, to: Math.min(entryOffset + pageSize, selected.entries.length), total: selected.entries.length})}</span>
            <button disabled={busy || entryOffset + pageSize >= selected.entries.length} onclick={() => entryOffset += pageSize}>{$t('next_page')}</button>
          </nav>
        {/if}
      {:else}
        <div class="empty">
          <span aria-hidden="true"><Icon name="playlist" size={30} /></span>
          <h2>{$t('a_collection_that_looks_like_you')}</h2>
          <p>{$t('create_a_playlist_or_choose_one')}</p>
          {#if musicAccess}<a href={resolve('music/')}>{$t('explore_music')}</a>{/if}
        </div>
      {/if}
    </section>
  </div>

  {#if $session?.user.role === 'administrator'}
    <details class="admin-policy">
      <summary>{$t('playlist_sharing_administration')}</summary>
      <p>{$t('these_options_apply_to_every_account')}</p>
      <label class="check"><input type="checkbox" bind:checked={policy.allowSharing} /> {$t('allow_sharing_between_users')}</label>
      <label class="check"><input type="checkbox" bind:checked={policy.allowPublic} /> {$t('allow_public_playlists_on_the_server')}</label>
      <button class="primary" disabled={busy} onclick={() => action(async () => { await playlistRequest('/api/v1/admin/playlists/policy', 'PUT', policy); notice = $t('sharing_permissions_saved'); })}>{$t('catalog_save_permissions')}</button>
    </details>
  {/if}
</main>

<style>
  main { width: 100%; max-width: var(--maxw); margin: 0 auto; padding: 20px var(--gutter) 80px; min-width: 0; color: var(--tx); }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  p, small { color: var(--mu); }
  p { margin: 0; font-size: 14px; line-height: 1.55; }

  .page-head { display: flex; justify-content: space-between; align-items: flex-end; gap: 24px; flex-wrap: wrap; }
  .eyebrow { font-size: 12px; font-weight: 700; letter-spacing: 0.07em; text-transform: uppercase; }
  h1 { margin: 4px 0 6px; font-size: clamp(32px, 4vw, 44px); font-weight: 800; letter-spacing: -0.03em; line-height: 1.02; }
  h2 { margin: 6px 0 4px; font-size: clamp(24px, 3vw, 34px); font-weight: 800; letter-spacing: -0.025em; line-height: 1.1; overflow-wrap: anywhere; }
  h2:focus { outline: none; }
  .create { display: flex; gap: 8px; width: min(420px, 100%); }
  .create label { flex: 1; min-width: 0; }

  input, select { width: 100%; box-sizing: border-box; height: 46px; padding: 0 14px; border: 1px solid transparent; border-radius: var(--r-sm); background: var(--pn); color: var(--tx); font: inherit; font-size: 15px; font-weight: 500; transition: border-color var(--t-fast) ease, background-color var(--t-fast) ease; }
  input:hover, select:hover { background: var(--pn-2); }
  input:focus, select:focus { outline: none; border-color: var(--ac); background: var(--bg-3); }
  label { display: flex; flex-direction: column; gap: 8px; font-size: 14px; font-weight: 700; color: var(--tx); }
  .field { display: grid; gap: 8px; }

  button, a.icon, .empty a { display: inline-flex; align-items: center; justify-content: center; gap: 8px; box-sizing: border-box; min-height: 44px; padding: 0 16px; border: 0; border-radius: var(--r-md); background: var(--pn-2); color: var(--tx); font: inherit; font-size: 14px; font-weight: 700; text-decoration: none; cursor: pointer; transition: background-color var(--t-fast) ease, opacity var(--t-fast) ease, transform var(--t-fast) var(--ease); }
  button:hover:not(:disabled), a.icon:hover, .empty a:hover { background: var(--pn-3); }
  button:active:not(:disabled) { transform: scale(0.97); }
  button:disabled { opacity: 0.45; cursor: default; }
  button:focus-visible, a:focus-visible, summary:focus-visible, input:focus-visible, select:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .primary, .primary:hover:not(:disabled) { background: var(--btn); color: var(--btn-tx); }
  .primary:hover:not(:disabled) { opacity: 0.9; }
  .ghost { background: transparent; }
  .icon { width: 40px; min-width: 40px; min-height: 40px; padding: 0; border-radius: 12px; background: transparent; color: var(--mu); }
  .icon:hover:not(:disabled) { color: var(--tx); }
  .icon.danger:hover:not(:disabled) { background: var(--err-soft); color: var(--err); }
  .up { display: inline-flex; transform: rotate(-90deg); }
  .down { display: inline-flex; transform: rotate(90deg); }

  .alert, .notice { margin-top: 20px; padding: 12px 14px; border-radius: var(--r-sm); font-weight: 600; }
  .alert { background: var(--err-soft); color: var(--err); }
  .notice { background: var(--ok-soft); color: var(--ok); }

  .workspace { display: grid; grid-template-columns: 320px minmax(0, 1fr); gap: 28px; align-items: start; margin-top: 28px; }
  aside, .detail { min-width: 0; }
  aside { position: sticky; top: calc(var(--nav-h, 72px) + 12px); }
  .tabs { display: flex; gap: 4px; padding: 4px; border-radius: var(--r-pill); background: var(--pn); overflow-x: auto; scrollbar-width: none; }
  .tabs::-webkit-scrollbar { display: none; }
  .tabs button { flex: 1 0 auto; min-height: 36px; padding: 0 12px; border-radius: var(--r-pill); background: transparent; color: var(--mu); font-size: 13px; font-weight: 650; white-space: nowrap; }
  .tabs button:hover:not(:disabled) { background: var(--pn-2); color: var(--tx); }
  .tabs button[aria-pressed='true'] { background: var(--tx); color: var(--bg); }

  .cards { display: grid; gap: 2px; margin: 14px 0 0; padding: 0; list-style: none; max-height: calc(100dvh - 260px); overflow-y: auto; overscroll-behavior: contain; }
  .card { width: 100%; justify-content: flex-start; gap: 12px; min-height: 64px; padding: 8px 10px 8px 8px; border-radius: var(--r-md); background: transparent; text-align: left; }
  .card:hover:not(:disabled) { background: var(--pn); }
  .card[aria-current='true'], .card[aria-current='true']:hover:not(:disabled) { background: var(--ac-soft); }
  .tile { display: grid; place-items: center; flex: none; width: 48px; height: 48px; border-radius: 14px; color: #fff; background: linear-gradient(135deg, hsl(var(--hue) 62% 46%), hsl(calc(var(--hue) + 48) 58% 28%)); box-shadow: inset 0 0 0 1px rgb(255 255 255 / 0.12); }
  .card-text { flex: 1; min-width: 0; }
  .card-text strong { display: block; font-size: 15px; font-weight: 700; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .card-text small, .entry-text small { display: block; margin-top: 2px; font-size: 13px; font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chevron { display: none; color: var(--mu); }
  .none { padding: 16px 10px; color: var(--mu); font-size: 14px; }
  .detail > .none { padding: 8px 28px 28px; }

  .detail { min-height: 460px; border: 1px solid var(--line); border-radius: var(--r-lg); background: var(--bg-2); overflow: hidden; }
  .back { display: none; }
  .hero { display: flex; align-items: flex-end; gap: 24px; padding: 28px; background: linear-gradient(180deg, hsl(var(--hue) 55% 40% / 0.32), transparent); }
  .mosaic { position: relative; display: grid; grid-template-columns: 1fr 1fr; flex: none; width: 184px; aspect-ratio: 1; border-radius: var(--r-md); overflow: hidden; background: linear-gradient(135deg, hsl(var(--hue) 62% 46%), hsl(calc(var(--hue) + 48) 58% 28%)); box-shadow: 0 18px 40px rgb(0 0 0 / 0.35); }
  .mosaic.single { grid-template-columns: 1fr; }
  .mosaic img { position: relative; width: 100%; height: 100%; object-fit: cover; }
  .mosaic-fallback { position: absolute; inset: 0; display: grid; place-items: center; color: rgb(255 255 255 / 0.9); }
  .hero-text { min-width: 0; }
  .badge { display: inline-flex; align-items: center; height: 24px; padding: 0 10px; border-radius: var(--r-pill); background: var(--pn-2); color: var(--tx); font-size: 12px; font-weight: 700; }
  .hero-actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 16px; }
  .hero-actions button[aria-expanded='true'] { background: var(--ac-soft); color: var(--ac); }

  .panel { display: grid; gap: 14px; margin: 0 28px; padding: 18px; border-radius: var(--r-md); background: var(--pn); }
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
  .results li, .entries li { display: flex; align-items: center; gap: 12px; min-height: 64px; padding: 6px 8px; border-radius: var(--r-sm); }
  .results li:hover, .entries li:hover { background: var(--pn); }
  .entries { padding: 16px 20px 20px; }
  .number { flex: none; width: 24px; color: var(--mu); font-size: 13px; font-weight: 600; font-variant-numeric: tabular-nums; text-align: center; }
  .thumb { position: relative; flex: none; width: 40px; aspect-ratio: 2 / 3; border-radius: 8px; overflow: hidden; background: var(--pn-2); }
  .thumb.square { aspect-ratio: 1; width: 48px; }
  .thumb img { width: 100%; height: 100%; object-fit: cover; }
  .entry-text { flex: 1; min-width: 0; }
  .entry-text strong { display: block; font-size: 15px; font-weight: 700; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .entry-actions { display: flex; align-items: center; gap: 2px; flex: none; }

  .pagination { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px; margin-top: 12px; font-size: 14px; }
  .detail > .pagination { margin: 0 20px 20px; }
  .pagination span { color: var(--mu); font-weight: 600; font-variant-numeric: tabular-nums; }

  .empty { display: flex; flex-direction: column; align-items: center; gap: 8px; max-width: 60ch; margin: 0 auto; padding: 80px 24px; text-align: center; }
  .empty > span { display: grid; place-items: center; width: 72px; height: 72px; margin-bottom: 8px; border-radius: 22px; background: var(--ac-soft); color: var(--ac); }
  .empty a { margin-top: 12px; }

  .admin-policy { margin-top: 28px; padding: 8px 24px 24px; border: 1px solid var(--line); border-radius: var(--r-lg); background: var(--bg-2); }
  .admin-policy summary { display: flex; align-items: center; min-height: 48px; font-size: 15px; font-weight: 700; cursor: pointer; }
  .admin-policy p { margin-bottom: 8px; }
  .check { flex-direction: row; align-items: center; gap: 12px; min-height: 44px; font-weight: 600; }
  .admin-policy > button { margin-top: 12px; }
  input[type='checkbox'] { flex: none; width: 20px; height: 20px; margin: 0; padding: 0; accent-color: var(--ac); }

  @media (max-width: 1023px) {
    .workspace { grid-template-columns: minmax(0, 1fr); gap: 16px; margin-top: 20px; }
    aside { position: static; }
    .cards { max-height: none; overflow: visible; }
    .chevron { display: inline-flex; }
    /* Phone and tablet: one screen at a time, the list or the open playlist. */
    .detail { display: none; }
    .has-selection aside, .has-selection .page-head { display: none; }
    .has-selection .detail { display: block; min-height: 0; }
    .back { display: inline-flex; margin: 12px 12px 0; padding: 0 12px; background: transparent; color: var(--mu); }
  }
  @media (max-width: 640px) {
    main { padding-top: 12px; padding-bottom: calc(92px + env(safe-area-inset-bottom, 0px)); }
    .page-head { flex-direction: column; align-items: stretch; gap: 16px; }
    .create { width: 100%; }
    .detail { margin: 0 calc(var(--gutter) * -1); border: 0; border-radius: 0; background: transparent; }
    .hero { flex-direction: column; align-items: center; gap: 16px; padding: 12px 20px 20px; text-align: center; }
    .mosaic { width: min(220px, 62vw); }
    .hero-actions { justify-content: center; }
    .hero-actions button { flex: 1 1 auto; }
    .panel { margin: 0 12px; padding: 14px; }
    .settings form:first-child { grid-template-columns: 1fr; }
    .entries { padding: 8px 4px 16px; }
    .entries li { gap: 10px; padding: 6px 4px; }
    .number { display: none; }
    .admin-policy { padding: 4px 16px 16px; border-radius: var(--r-md); }
  }
</style>
