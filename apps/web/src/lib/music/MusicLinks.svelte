<script lang="ts">
  import { resolve } from '$app/paths';
  import { albumPath, artistPath, pageArtist } from './links';
  import type { OnlineSource } from './queue';
  import { t } from '../i18n';

  /** Artist and album of a track, each leading to its page. An online title names its service instead of an album. */
  let { track, library, show = 'both', onnavigate }: {
    track: { artist?: string; album?: string; albumArtist?: string; online?: OnlineSource };
    library?: string;
    show?: 'artist' | 'album' | 'both';
    onnavigate?: () => void;
  } = $props();
</script>

{#if track.online}{#if show !== 'album'}<span>{track.artist || $t('unknown_artist')}</span>{/if}{#if show === 'both'}<span class="separator" aria-hidden="true">—</span>{/if}{#if show !== 'artist'}{#if track.online.pageUrl}<a href={track.online.pageUrl} target="_blank" rel="external noopener noreferrer" title={$t('open_on_service', { service: track.online.service })}>{track.online.service}</a>{:else}<span>{track.online.service}</span>{/if}{/if}{:else}{#if show !== 'album'}{#if pageArtist(track)}<a href={resolve(artistPath(track, library))} title={$t('go_to_artist')} onclick={onnavigate}>{track.artist || pageArtist(track)}</a>{:else}<span>{$t('unknown_artist')}</span>{/if}{/if}{#if show === 'both' && track.album}<span class="separator" aria-hidden="true">—</span>{/if}{#if show !== 'artist' && track.album}<a href={resolve(albumPath(track, library))} title={$t('go_to_album')} onclick={onnavigate}>{track.album}</a>{/if}{/if}

<style>
  a { color: inherit; border-radius: 4px; transition: color var(--t-fast) ease; }
  a:hover { color: var(--tx); text-decoration: underline; text-underline-offset: 3px; }
  .separator { margin: 0 0.4em; }
</style>
