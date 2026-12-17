<script lang="ts">
  import { resolve } from '$app/paths';
  import { albumPath, artistPath, pageArtist } from './links';
  import { t } from '../i18n';

  /** Artist and album of a track, each leading to its page. */
  let { track, library, show = 'both', onnavigate }: {
    track: { artist?: string; album?: string; albumArtist?: string };
    library?: string;
    show?: 'artist' | 'album' | 'both';
    onnavigate?: () => void;
  } = $props();
</script>

{#if show !== 'album'}{#if pageArtist(track)}<a href={resolve(artistPath(track, library))} title={$t('go_to_artist')} onclick={onnavigate}>{track.artist || pageArtist(track)}</a>{:else}<span>{$t('unknown_artist')}</span>{/if}{/if}{#if show === 'both' && track.album}<span class="separator" aria-hidden="true">—</span>{/if}{#if show !== 'artist' && track.album}<a href={resolve(albumPath(track, library))} title={$t('go_to_album')} onclick={onnavigate}>{track.album}</a>{/if}

<style>
  a { color: inherit; border-radius: 4px; transition: color var(--t-fast) ease; }
  a:hover { color: var(--tx); text-decoration: underline; text-underline-offset: 3px; }
  .separator { margin: 0 0.4em; }
</style>
