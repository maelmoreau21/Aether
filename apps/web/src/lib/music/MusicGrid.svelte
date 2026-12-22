<script lang="ts">
  import { resolve } from '$app/paths';
  import { itemKey, selectionTracks, type Album, type Artist } from './library.svelte';
  import { albumPath, musicPath } from './links';
  import { musicQueue, playMusic } from './queue';
  import Icon from '../ui/Icon.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import { t } from '../i18n';

  /** Covers of albums or artists. `byline` is off on an artist's own page; `row` keeps a single scrolling line. */
  let { items, library, byline = true, row = false }: { items: (Album | Artist)[]; library?: string; byline?: boolean; row?: boolean } = $props();

  const isAlbum = (item: Album | Artist): item is Album => 'album' in item;
  const playingTrack = $derived($musicQueue.playing ? $musicQueue.tracks[$musicQueue.index] : undefined);
  let starting = $state('');

  const isPlaying = (item: Album) => playingTrack?.album === item.album && (playingTrack.albumArtist || playingTrack.artist) === item.albumArtist;

  async function play(item: Album) {
    if (isPlaying(item)) { musicQueue.update(queue => ({ ...queue, playing: false })); return; }
    starting = itemKey(item);
    playMusic(await selectionTracks({ album: item.album, artist: item.albumArtist, library }));
    starting = '';
  }
</script>

<ul class="covers" class:row>
  {#each items as item, index (itemKey(item))}
    <li>
      {#if isAlbum(item)}
        {@const playing = isPlaying(item)}
        <div class="cover">
          <a href={resolve(albumPath(item, library))} aria-label={$t('open_album', { title: item.album })}><MusicArtwork src={item.coverUrl} label={item.album} eager={index < 12} /></a>
          <button type="button" class="play" class:playing disabled={starting === itemKey(item)} onclick={() => play(item)} aria-label={$t(playing ? 'pause_title' : 'play_title', { title: item.album })}><Icon name={playing ? 'pause' : 'play'} size={20} /></button>
        </div>
        <a class="name" href={resolve(albumPath(item, library))} tabindex="-1">{item.album}</a>
        {#if byline}{#if item.albumArtist}<a class="by" href={resolve(musicPath({ artist: item.albumArtist, library }))}>{item.albumArtist}</a>{:else}<span class="by">{$t('unknown_artist')}</span>{/if}
        {:else}<span class="by">{$t('track_count', { count: item.trackCount })}</span>{/if}
      {:else}
        <a class="artist" href={resolve(musicPath({ artist: item.artist, library }))} aria-label={$t('open_artist', { title: item.artist })}>
          <span class="cover"><MusicArtwork src={item.imageUrl} label={item.artist} circular eager={index < 12} /></span>
          <span class="name">{item.artist}</span>
          <span class="by">{$t('album_count', { count: item.albumCount })}</span>
        </a>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .covers { display: grid; grid-template-columns: repeat(auto-fill, minmax(var(--poster-base, 170px), 1fr)); gap: 32px 20px; margin: 0; padding: 0; list-style: none; }
  .row { grid-template-columns: none; grid-auto-flow: column; grid-auto-columns: var(--poster-base, 170px); overflow-x: auto; overscroll-behavior-x: contain; scroll-snap-type: x proximity; scrollbar-width: none; margin-inline: calc(var(--gutter) * -1); padding-inline: var(--gutter); scroll-padding-inline: var(--gutter); }
  .row::-webkit-scrollbar { display: none; }
  .row li { scroll-snap-align: start; }
  li { min-width: 0; }
  .cover { position: relative; display: block; aspect-ratio: 1; margin-bottom: 10px; border-radius: var(--r-sm); }
  .cover > a { display: block; height: 100%; border-radius: inherit; box-shadow: 0 6px 18px var(--shadow-c); }
  .play { position: absolute; right: 10px; bottom: 10px; display: grid; place-items: center; width: 44px; height: 44px; min-height: 44px; padding: 0; border: 0; border-radius: 50%; corner-shape: round; background: rgb(20 22 30 / 0.72); color: #fff; backdrop-filter: blur(12px); opacity: 0; transform: translateY(4px); transition: opacity var(--t-med) ease, transform var(--t-med) var(--ease), background-color var(--t-fast) ease; }
  .play :global(svg) { fill: currentColor; }
  .play:hover { background: var(--ac); color: var(--on-ac); }
  .cover:hover .play, .play:focus-visible, .play.playing { opacity: 1; transform: none; }
  .name, .by { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; line-height: 1.4; }
  .name { font-size: 14px; font-weight: 700; color: var(--tx); }
  .by { font-size: 13px; font-weight: 500; color: var(--mu); }
  a.name:hover, a.by:hover { text-decoration: underline; text-underline-offset: 3px; }
  a.by:hover { color: var(--tx); }
  .artist { display: block; text-align: center; }
  .artist .cover { border-radius: 50%; transition: transform var(--t-slow) var(--ease); }
  .artist:hover .cover { transform: scale(1.03); }
  @media (hover: none) { .play { opacity: 1; transform: none; width: 40px; height: 40px; min-height: 40px; right: 8px; bottom: 8px; } }
  @media (max-width: 639px) { .covers:not(.row) { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 24px 16px; } .row { gap: 14px; } }
</style>
