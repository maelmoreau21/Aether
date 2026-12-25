<script lang="ts">
  import { resolve } from '$app/paths';
  import { albumPath, artistPath, pageArtist } from './links';
  import { session } from '../auth/session';
  import { editor } from './editor.svelte';
  import { isFavorite, toggleFavorite } from './favorites.svelte';
  import { enqueueMusic, playNext, type MusicTrack } from './queue';
  import PlaylistPicker from './PlaylistPicker.svelte';
  import Icon from '../ui/Icon.svelte';
  import Menu from '../ui/Menu.svelte';
  import MenuItem from '../ui/MenuItem.svelte';
  import { t } from '../i18n';

  /**
   * Everything that can be done with a track. `queue` is off for the one already playing. An online
   * title can only be queued: the rest belongs to the library.
   */
  let { track, library, queue = true, onnavigate }: { track: MusicTrack; library?: string; queue?: boolean; onnavigate?: () => void } = $props();

  let menu = $state<Menu>();
  let open = $state(false);
  let picking = $state(false);
  const label = $derived($t('track_options', { title: track.title }));
</script>

<div class="track-menu">
  <button type="button" class="trigger" aria-label={label} title={label} aria-haspopup="menu" aria-expanded={open} onclick={event => menu?.toggle(event.currentTarget)}><Icon name="more" size={20} /></button>
  <Menu bind:this={menu} bind:open {label} title={track.title} width={264} onclose={() => (picking = false)}>
    {#if picking}
      <PlaylistPicker id={track.id} kind="music" onback={() => (picking = false)} />
    {:else}
      {#if queue}
        <MenuItem icon="chapter-next" onclick={() => playNext(track)}>{$t('play_next')}</MenuItem>
        <MenuItem icon="queue" onclick={() => enqueueMusic(track)}>{$t('add_to_queue')}</MenuItem>
      {/if}
      {#if !track.online}
        {#if queue}<hr />{/if}
        <MenuItem icon="heart" fill={isFavorite(track)} onclick={() => toggleFavorite(track)}>{$t(isFavorite(track) ? 'remove_from_favourites' : 'add_to_favourites')}</MenuItem>
        <MenuItem icon="playlist" stay more onclick={() => (picking = true)}>{$t('add_to_playlist')}</MenuItem>
        {#if track.album || pageArtist(track)}<hr />{/if}
        {#if track.album}<MenuItem icon="music" href={resolve(albumPath(track, library))} onclick={onnavigate}>{$t('go_to_album')}</MenuItem>{/if}
        {#if pageArtist(track)}<MenuItem icon="profile" href={resolve(artistPath(track, library))} onclick={onnavigate}>{$t('go_to_artist')}</MenuItem>{/if}
        {#if $session?.user.role === 'administrator'}<hr /><MenuItem icon="edit" onclick={() => (editor.target = { track: track.id })}>{$t('edit_music_information')}</MenuItem>{/if}
      {/if}
    {/if}
  </Menu>
</div>

<style>
  .track-menu { flex: none; }
  .trigger { display: grid; place-items: center; width: 40px; height: 40px; min-height: 40px; padding: 0; border: 0; border-radius: var(--r-sm); background: none; color: var(--mu); }
  .trigger:hover, .trigger[aria-expanded='true'] { background: var(--pn-2); color: var(--tx); }
</style>
