<script lang="ts">
  import { musicQueue, playMusic } from './queue';
  import type { LibraryTrack } from './library.svelte';
  import { clock } from './links';
  import FavoriteButton from './FavoriteButton.svelte';
  import Equalizer from './Equalizer.svelte';
  import Icon from '../ui/Icon.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import MusicLinks from './MusicLinks.svelte';
  import TrackMenu from './TrackMenu.svelte';
  import { t } from '../i18n';

  /**
   * `album`: numbered titles, the artist only when it differs from the album's.
   * `artist`: cover and album. `library`: cover, artist and album.
   */
  let { tracks, layout, albumArtist = '', library }: {
    tracks: LibraryTrack[]; layout: 'album' | 'artist' | 'library'; albumArtist?: string; library?: string;
  } = $props();

  const current = $derived($musicQueue.tracks[$musicQueue.index]?.id);
  const discs = $derived(layout === 'album' && new Set(tracks.map(track => track.discNumber ?? 1)).size > 1);

  function activate(track: LibraryTrack, index: number) {
    if (track.id === current) musicQueue.update(queue => ({ ...queue, playing: !queue.playing }));
    else playMusic(tracks, index);
  }
</script>

<ol class="tracks {layout}">
  {#each tracks as track, index (track.id)}
    {@const active = track.id === current}
    {@const playing = active && $musicQueue.playing}
    {#if discs && (index === 0 || (tracks[index - 1].discNumber ?? 1) !== (track.discNumber ?? 1))}
      <li class="disc">{$t('disc_number', { number: track.discNumber ?? 1 })}</li>
    {/if}
    <li class="track" class:active>
      <button type="button" class="hit" onclick={() => activate(track, index)} aria-label={$t(playing ? 'pause_title' : 'play_title', { title: track.title })}></button>
      <span class="lead" class:cover={layout !== 'album'}>
        {#if layout === 'album'}<span class="number">{track.trackNumber ?? index + 1}</span>{:else}<MusicArtwork src={track.coverUrl} label={track.album || track.title} />{/if}
        {#if active}<span class="state"><Equalizer {playing} /></span>{/if}
        <span class="action"><Icon name={playing ? 'pause' : 'play'} size={18} /></span>
      </span>
      <span class="title">
        <strong>{track.title}</strong>
        {#if layout === 'library'}<small class="stacked"><MusicLinks {track} {library} /></small>
        {:else if layout === 'artist'}{#if track.album}<small class="stacked"><MusicLinks {track} {library} show="album" /></small>{/if}
        {:else if track.artist && track.artist !== albumArtist}<small><MusicLinks {track} {library} show="artist" /></small>{/if}
      </span>
      {#if layout === 'library'}<span class="column"><MusicLinks {track} {library} show="artist" /></span>{/if}
      {#if layout !== 'album'}<span class="column"><MusicLinks {track} {library} show="album" /></span>{/if}
      <span class="duration">{track.duration === null ? '' : clock(track.duration)}</span>
      <div class="tools"><FavoriteButton {track} quiet /><TrackMenu {track} {library} /></div>
    </li>
  {/each}
</ol>

<style>
  .tracks { margin: 0; padding: 0; list-style: none; }
  .track { position: relative; display: grid; grid-template-columns: 44px minmax(0, 1fr) auto auto; align-items: center; gap: 16px; min-height: 52px; padding: 4px 8px; border-radius: var(--r-sm); transition: background-color var(--t-fast) ease; }
  .album .track { grid-template-columns: 32px minmax(0, 1fr) auto auto; }
  .artist .track { grid-template-columns: 44px minmax(0, 3fr) minmax(0, 2fr) auto auto; }
  .library .track { grid-template-columns: 44px minmax(0, 3fr) minmax(0, 2fr) minmax(0, 2fr) auto auto; }
  .track::before { content: ''; position: absolute; inset: 0 8px auto; height: 1px; background: var(--line); }
  .track:first-child::before, .disc + .track::before { display: none; }
  .track:hover, .track:has(.hit:focus-visible) { background: var(--pn); }
  .track:has(:global(details[open])) { z-index: 5; background: var(--pn); }

  /* The whole row plays; links and the menu sit above it. */
  .hit { position: absolute; inset: 0; width: 100%; min-height: 0; padding: 0; border: 0; border-radius: inherit; background: none; cursor: pointer; }
  .hit:focus-visible { outline: 2px solid var(--ac); outline-offset: -2px; }
  .hit:active { filter: none; }
  .track > :global(:not(.hit)) { position: relative; }
  .track > :is(span) { pointer-events: none; }
  .track :global(a) { pointer-events: auto; }

  .lead { display: grid; place-items: center; width: 100%; color: var(--mu); font-size: 15px; font-weight: 600; font-variant-numeric: tabular-nums; }
  .lead > :global(*) { grid-area: 1 / 1; }
  .cover { grid-template: 100% / 100%; width: 44px; height: 44px; border-radius: var(--r-xs); overflow: hidden; }
  .state, .action { display: grid; place-items: center; width: 100%; height: 100%; }
  .cover :is(.state, .action) { background: rgb(6 8 14 / 0.55); color: #fff; }
  .action { opacity: 0; color: var(--tx); }
  .action :global(svg) { fill: currentColor; }
  .track:hover .action, .track:has(.hit:focus-visible) .action { opacity: 1; }
  .track:hover .state, .active .number, .track:has(.hit:focus-visible) .state, .album .track:hover .number, .album .track:has(.hit:focus-visible) .number { opacity: 0; }

  .tools { display: flex; align-items: center; }
  /* Hearts stay out of the way until the row is pointed at, unless the title is loved. */
  .track:not(:hover, :focus-within) .tools :global(.favorite.quiet[aria-pressed='false']) { opacity: 0; }

  .title { display: block; min-width: 0; }
  strong, small, .column { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  strong { font-size: 15px; font-weight: 650; line-height: 1.4; color: var(--tx); }
  .active strong { color: var(--ac); }
  small, .column, .duration { font-size: 14px; font-weight: 500; color: var(--mu); }
  small { font-size: 13px; line-height: 1.4; }
  .stacked { display: none; }
  .duration { min-width: 40px; text-align: right; font-variant-numeric: tabular-nums; }
  .disc { padding: 24px 8px 8px; font-size: 14px; font-weight: 700; color: var(--mu); }
  .disc:first-child { padding-top: 0; }

  @media (max-width: 900px) {
    .library .track, .artist .track { grid-template-columns: 44px minmax(0, 1fr) auto auto; }
    .column { display: none; }
    .stacked { display: block; }
  }
  @media (max-width: 600px) {
    .track, .library .track, .artist .track { grid-template-columns: 44px minmax(0, 1fr) auto; gap: 12px; padding: 4px 0; min-height: 56px; }
    .album .track { grid-template-columns: 24px minmax(0, 1fr) auto; }
    .track::before { inset-inline: 0; }
    .duration { display: none; }
    .tools :global(.favorite.quiet[aria-pressed='false']) { display: none; }
  }
  @media (hover: none) { .track:hover { background: none; } .track:hover .action { opacity: 0; } .track:hover .state { opacity: 1; } .album .track:not(.active):hover .number { opacity: 1; } }
</style>
