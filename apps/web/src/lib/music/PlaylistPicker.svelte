<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { playlistRequest, type Playlist } from './playlists';
  import MenuItem from '../ui/MenuItem.svelte';
  import Icon from '../ui/Icon.svelte';
  import { t } from '../i18n';

  /**
   * The account's playlists, inside a `Menu`: one press adds the title, another takes it back.
   * `onback` returns to the menu it was opened from.
   */
  let { id, kind = 'work', onback }: { id: string; kind?: 'work' | 'music'; onback?: () => void } = $props();

  let lists = $state<Playlist[] | null>(null);
  let added = $state<string[]>([]);
  let creating = $state(false);
  let name = $state('');
  let error = $state('');
  let busy = $state(false);
  let input = $state<HTMLInputElement>();
  let root: HTMLDivElement;

  const entry = (list: string) => kind === 'music'
    ? `/api/v1/playlists/${encodeURIComponent(list)}/music/${encodeURIComponent(id)}`
    : `/api/v1/lists/${encodeURIComponent(list)}/items/${encodeURIComponent(id)}`;

  async function run(task: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = '';
    try { await task(); } catch (cause) { error = (cause as Error).message; } finally { busy = false; }
  }
  async function load() {
    lists = (await playlistRequest<{ lists: Playlist[] }>('/api/v1/lists')).lists.filter(list => list.owned);
  }
  const choose = (list: Playlist) => run(async () => {
    const present = added.includes(list.id);
    await playlistRequest(entry(list.id), present ? 'DELETE' : 'PUT');
    added = present ? added.filter(item => item !== list.id) : [...added, list.id];
  });
  function create(event: SubmitEvent) {
    event.preventDefault();
    if (!name.trim()) return;
    void run(async () => {
      const list = await playlistRequest<{ id: string }>('/api/v1/lists', 'POST', { name: name.trim() });
      await playlistRequest(entry(list.id), 'PUT');
      added = [...added, list.id];
      name = '';
      creating = false;
      await load();
    });
  }
  async function startCreating() { creating = true; await tick(); input?.focus(); }

  onMount(() => {
    // The entry that opened this list is gone: the focus moves on to the list.
    root.querySelector<HTMLElement>('[role="menuitem"]')?.focus({ preventScroll: true });
    void run(load);
  });
</script>

<div class="picker" bind:this={root}>
  {#if onback}<MenuItem icon="back" stay onclick={onback}><strong>{$t('add_to_playlist')}</strong></MenuItem><hr />
  {:else}<p class="heading">{$t('add_to_playlist')}</p>{/if}

  <div class="lists">
    {#each lists ?? [] as list (list.id)}
      <button type="button" class="list" role="menuitemcheckbox" aria-checked={added.includes(list.id)} tabindex="-1" aria-disabled={busy} onclick={() => choose(list)}>
        <span class="box" aria-hidden="true">{#if added.includes(list.id)}<Icon name="check" size={14} />{/if}</span><span class="name">{list.name}</span>
      </button>
    {:else}
      {#if lists && !creating}<p class="none">{$t('playlist_picker_empty')}</p>{/if}
    {/each}
  </div>

  {#if creating}
    <form onsubmit={create}>
      <input bind:this={input} bind:value={name} required maxlength="100" aria-label={$t('catalog_new_playlist')} placeholder={$t('playlist_name_placeholder')} />
      <button class="create" disabled={busy || !name.trim()}>{$t('create_and_add')}</button>
    </form>
  {:else}<MenuItem icon="plus" stay onclick={startCreating}>{$t('catalog_new_playlist')}</MenuItem>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</div>

<style>
  .heading { margin: 0; padding: 8px 12px 10px; font-size: 15px; font-weight: 800; }
  .lists { max-height: 264px; overflow-y: auto; overscroll-behavior: contain; scrollbar-width: thin; }
  .list { display: flex; align-items: center; gap: 12px; width: 100%; min-height: 42px; padding: 6px 12px; border: 0; border-radius: var(--radius-sm); background: none; color: var(--tx); font: inherit; font-size: 14px; font-weight: 600; text-align: left; cursor: pointer; }
  .list:hover, .list:focus-visible { background: var(--pn-2); }
  .list:focus { outline: none; }
  .list:focus-visible { outline: 2px solid var(--ac); outline-offset: -2px; }
  .box { display: grid; place-items: center; flex: none; width: 20px; height: 20px; border: 1.5px solid var(--mu-2); border-radius: var(--radius-xs); }
  [aria-checked='true'] .box { border-color: var(--btn); background: var(--btn); color: var(--btn-tx); }
  .name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .none, .error { margin: 0; padding: 4px 12px 10px; color: var(--mu); font-size: 13px; line-height: 1.45; }
  .error { padding-top: 8px; color: var(--err); }
  form { display: grid; gap: 8px; padding: 8px 6px 6px; }
  input { box-sizing: border-box; width: 100%; min-height: 44px; padding: 0 14px; border: 1px solid var(--line-2); border-radius: var(--r-sm); background: var(--pn); color: var(--tx); font: inherit; }
  .create { min-height: 42px; border: 0; border-radius: var(--r-sm); background: var(--btn); color: var(--btn-tx); font: inherit; font-weight: 700; }
  .create:disabled { opacity: 0.45; }
  :global(.sheet) .heading { display: none; }
  @media (max-width: 760px) { .list { min-height: 50px; gap: 14px; font-size: 16px; } input { font-size: 16px; } }
</style>
