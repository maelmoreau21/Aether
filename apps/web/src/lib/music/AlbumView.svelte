<script lang="ts">
  import { untrack } from 'svelte';
  import { resolve } from '$app/paths';
  import { itemKey, musicList } from './library.svelte';
  import { musicPath } from './links';
  import MusicGrid from './MusicGrid.svelte';
  import MusicHero from './MusicHero.svelte';
  import MusicState from './MusicState.svelte';
  import TrackList from './TrackList.svelte';
  import { t } from '../i18n';

  let { album, artist = '', library }: { album: string; artist?: string; library?: string } = $props();

  const tracks = $derived(musicList('tracks', { album, artist, library }, 200));
  const others = $derived(artist ? musicList('albums', { artist, library }) : null);
  $effect(() => { const [list, more] = [tracks, others]; untrack(() => { void list.all(); void more?.ensure(); }); });

  const cover = $derived(tracks.items.find(track => track.coverUrl)?.coverUrl);
  const minutes = $derived(Math.round(tracks.items.reduce((sum, track) => sum + (track.duration ?? 0), 0) / 60));
  const length = $derived(minutes >= 60 ? $t('music_hours', { hours: Math.floor(minutes / 60), minutes: minutes % 60 }) : $t('music_minutes', { minutes }));
  const otherAlbums = $derived(others?.items.filter(item => itemKey(item) !== JSON.stringify([artist, album])) ?? []);
</script>

{#if tracks.items.length}
  <MusicHero title={album} {cover} target={{ album, artist, library, imageUrl: cover, edited: tracks.items.some(track => track.edited) }} tracks={tracks.items} details={[$t('track_count', { count: tracks.total }), ...(minutes ? [length] : [])].join(' · ')}>
    {#snippet subtitle()}{#if artist}<a href={resolve(musicPath({ artist, library }))}>{artist}</a>{:else}{$t('unknown_artist')}{/if}{/snippet}
  </MusicHero>
  <TrackList tracks={tracks.items} layout="album" albumArtist={artist} {library} />
  {#if otherAlbums.length}
    <section>
      <h2><a href={resolve(musicPath({ artist, library }))}>{$t('more_from_artist', { artist })}</a></h2>
      <MusicGrid items={otherAlbums.slice(0, 20)} {library} byline={false} row />
    </section>
  {/if}
{:else}
  <MusicState list={tracks} />
{/if}

<style>
  section { margin-top: 56px; }
  h2 { margin: 0 0 18px; font-size: 22px; font-weight: 800; letter-spacing: -0.02em; }
  h2 a:hover { text-decoration: underline; text-underline-offset: 4px; }
</style>
