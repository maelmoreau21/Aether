<script lang="ts">
  import { isFavorite, toggleFavorite } from './favorites.svelte';
  import type { MusicTrack } from './queue';
  import Icon from '../ui/Icon.svelte';
  import { t } from '../i18n';

  /** `quiet` lets a list hide the empty hearts of the rows nobody points at. */
  let { track, size = 20, quiet = false }: { track: MusicTrack; size?: number; quiet?: boolean } = $props();
  const loved = $derived(isFavorite(track));
</script>

<!-- Hearts, like playlists, hold titles of the library. -->
{#if !track.online}<button type="button" class="favorite" class:quiet aria-pressed={loved} onclick={() => toggleFavorite(track)} aria-label={$t('favorite_title', { title: track.title })} title={$t(loved ? 'remove_from_favourites' : 'add_to_favourites')}><Icon name="heart" {size} /></button>{/if}

<style>
  button { display: grid; place-items: center; flex: none; width: 40px; height: 40px; min-height: 40px; padding: 0; border: 0; border-radius: var(--r-sm); background: none; color: var(--mu); cursor: pointer; transition: color var(--t-fast) ease, background-color var(--t-fast) ease, transform var(--t-fast) var(--ease), opacity var(--t-fast) ease; }
  button:hover { background: var(--pn-2); color: var(--tx); }
  button:active { transform: scale(0.88); }
  button[aria-pressed='true'] { color: var(--ac); }
  button[aria-pressed='true'] :global(svg) { fill: currentColor; }
</style>
