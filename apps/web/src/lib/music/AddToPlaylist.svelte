<script lang="ts">
  import { playlistRequest, type Playlist } from './playlists';
  import Icon from '../ui/Icon.svelte';
  import { t } from '../i18n';

  /** Entry of the title menu that unfolds the account's playlists. */
  let { id }: { id: string } = $props();
  let lists = $state<Playlist[]>([]);
  let notice = $state('');
  let busy = $state(false);

  async function load() {
    try { lists = (await playlistRequest<{ lists: Playlist[] }>('/api/v1/lists')).lists.filter(list => list.owned); }
    catch (error) { notice = (error as Error).message; }
  }
  async function add(list: Playlist) {
    busy = true;
    notice = '';
    try {
      await playlistRequest(`/api/v1/playlists/${encodeURIComponent(list.id)}/music/${encodeURIComponent(id)}`, 'PUT');
      notice = $t('added_to_playlist', { name: list.name });
    } catch (error) { notice = (error as Error).message; }
    finally { busy = false; }
  }
</script>

<details ontoggle={event => { if (event.currentTarget.open) void load(); }}>
  <summary><Icon name="playlist" size={18} /><span>{$t('add_to_playlist')}</span><span class="chevron"><Icon name="chevron-down" size={16} /></span></summary>
  {#each lists as list (list.id)}<button type="button" disabled={busy} onclick={() => add(list)}>{list.name}</button>{:else}<p>{$t('create_playlist_hint')}</p>{/each}
  {#if notice}<p role="status">{notice}</p>{/if}
</details>

<style>
  summary, button { display: flex; align-items: center; gap: 12px; width: 100%; min-height: 42px; padding: 0 12px; border: 0; border-radius: var(--radius-sm); background: none; color: var(--tx); font: inherit; font-size: 14px; font-weight: 600; text-align: left; cursor: pointer; }
  summary { list-style: none; }
  summary::-webkit-details-marker { display: none; }
  summary :global(svg) { flex: none; color: var(--mu); }
  .chevron { display: grid; margin-left: auto; transition: transform var(--t-fast) ease; }
  [open] .chevron { transform: rotate(180deg); }
  button { padding-left: 42px; }
  summary:hover, button:hover:not(:disabled) { background: var(--pn); }
  summary:focus-visible, button:focus-visible { outline: 2px solid var(--ac); outline-offset: -2px; }
  button:disabled { opacity: 0.45; cursor: default; }
  p { margin: 0; padding: 8px 12px 8px 42px; font-size: 13px; line-height: 1.45; color: var(--mu); }
</style>
