<script lang="ts">
  import { resolve } from '$app/paths';
  import { albumPath, artistPath, pageArtist } from './links';
  import { session } from '../auth/session';
  import { editor } from './editor.svelte';
  import { isFavorite, toggleFavorite } from './favorites.svelte';
  import { enqueueMusic, playNext, type MusicTrack } from './queue';
  import AddToPlaylist from './AddToPlaylist.svelte';
  import Icon from '../ui/Icon.svelte';
  import { dismissibleDetails } from '../ui/dismissible-details';
  import { t } from '../i18n';

  /**
   * Everything that can be done with a track. `queue` is off for the one already playing. An online
   * title can only be queued: the rest belongs to the library.
   */
  let { track, library, queue = true, onnavigate }: { track: MusicTrack; library?: string; queue?: boolean; onnavigate?: () => void } = $props();

  let details = $state<HTMLDetailsElement>();
  let above = $state(false);

  let open = $state(false);

  function toggled() {
    open = Boolean(details?.open);
    if (!details || !open) return;
    const player = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--music-player-height')) || 0;
    const { top, bottom } = details.getBoundingClientRect();
    above = window.innerHeight - player - bottom < 370 && top > 370;
  }
  function act(action: (track: MusicTrack) => void) { action(track); if (details) details.open = false; }
</script>

<details class="track-menu" bind:this={details} use:dismissibleDetails ontoggle={toggled}>
  <summary aria-label={$t('track_options', { title: track.title })} title={$t('track_options', { title: track.title })}><Icon name="more" size={20} /></summary>
  <!-- Rendered on demand: a long list holds hundreds of these menus. -->
  {#if open}<div class="menu" class:above>
    {#if queue}
      <button type="button" onclick={() => act(playNext)}><Icon name="chapter-next" size={18} />{$t('play_next')}</button>
      <button type="button" onclick={() => act(enqueueMusic)}><Icon name="playlist" size={18} />{$t('add_to_queue')}</button>
    {/if}
    {#if !track.online}
    {#if queue}<hr />{/if}
    <button type="button" onclick={() => act(toggleFavorite)}><Icon name="heart" size={18} />{$t(isFavorite(track) ? 'remove_from_favourites' : 'add_to_favourites')}</button>
    <AddToPlaylist id={track.id} />
    {#if track.album}<a href={resolve(albumPath(track, library))} onclick={onnavigate}><Icon name="music" size={18} />{$t('go_to_album')}</a>{/if}
    {#if pageArtist(track)}<a href={resolve(artistPath(track, library))} onclick={onnavigate}><Icon name="profile" size={18} />{$t('go_to_artist')}</a>{/if}
    {#if $session?.user.role === 'administrator'}<hr /><button type="button" onclick={() => act(() => editor.target = { track: track.id })}><Icon name="edit" size={18} />{$t('edit_music_information')}</button>{/if}
    {/if}
  </div>{/if}
</details>

<style>
  .track-menu { position: relative; flex: none; }
  .track-menu[open] { z-index: 20; }
  summary { display: grid; place-items: center; width: 40px; height: 40px; min-height: 40px; border-radius: var(--r-sm); color: var(--mu); list-style: none; cursor: pointer; transition: background-color var(--t-fast) ease, color var(--t-fast) ease; }
  summary::-webkit-details-marker { display: none; }
  summary:hover, [open] > summary { background: var(--pn-2); color: var(--tx); }
  .menu { position: absolute; top: calc(100% + 4px); right: 0; width: min(260px, calc(100vw - 48px)); max-height: 360px; overflow-y: auto; overscroll-behavior: contain; scrollbar-width: none; padding: 6px; border: 1px solid var(--line); border-radius: var(--r-md); background: var(--bg-3); color: var(--tx); box-shadow: var(--shadow); text-align: left; }
  .menu::-webkit-scrollbar { display: none; }
  .menu.above { top: auto; bottom: calc(100% + 4px); }
  .menu > :is(a, button) { display: flex; align-items: center; gap: 12px; width: 100%; min-height: 42px; padding: 0 12px; border: 0; border-radius: var(--radius-sm); background: none; color: var(--tx); font: inherit; font-size: 14px; font-weight: 600; text-align: left; cursor: pointer; }
  .menu > :is(a, button):hover { background: var(--pn); }
  .menu > :is(a, button) :global(svg) { flex: none; color: var(--mu); }
  hr { height: 1px; margin: 6px 12px; border: 0; background: var(--line); }
</style>
