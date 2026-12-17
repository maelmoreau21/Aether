<script lang="ts">
  import { untrack } from 'svelte';
  import { musicList, whenNear } from './library.svelte';
  import { pageArtist } from './links';
  import MusicGrid from './MusicGrid.svelte';
  import MusicHero from './MusicHero.svelte';
  import MusicState from './MusicState.svelte';
  import TrackList from './TrackList.svelte';
  import { t } from '../i18n';

  let { artist, library }: { artist: string; library?: string } = $props();

  const albums = $derived(musicList('albums', { artist, library }));
  const owned = $derived(musicList('tracks', { artist, library }, 200));
  // A performer only credited inside compilations owns no album: their titles come from the search.
  const credited = $derived(owned.ready && !owned.total ? musicList('tracks', { q: artist, library }, 200) : null);
  $effect(() => { const [first, second] = [albums, owned]; untrack(() => { void first.ensure(); void second.ensure(); }); });
  $effect(() => { const list = credited; untrack(() => void list?.ensure()); });

  const source = $derived(credited ?? owned);
  const tracks = $derived(credited ? credited.items.filter(track => pageArtist(track) === artist) : owned.items);
  const self = $derived(musicList('artists', { artist, library }));
  $effect(() => { const list = self; untrack(() => void list.ensure()); });
  const picture = $derived(self.items[0]?.imageUrl);
  const cover = $derived(albums.items.find(album => album.coverUrl)?.coverUrl ?? tracks.find(track => track.coverUrl)?.coverUrl);
</script>

{#if tracks.length}
  <MusicHero title={artist} cover={picture} ambient={picture ?? cover} target={{ artist, library, imageUrl: picture, edited: tracks.some(track => track.edited) }} circular {tracks} details={[...(albums.total ? [$t('album_count', { count: albums.total })] : []), $t('track_count', { count: credited ? tracks.length : owned.total })].join(' · ')} />
  {#if albums.items.length}
    <section>
      <h2>{$t('music_albums')}</h2>
      <MusicGrid items={albums.items} {library} byline={false} />
      {#if !albums.complete}{#key albums.items.length}<div use:whenNear={() => void albums.more()}></div>{/key}{/if}
    </section>
  {/if}
  <section>
    <h2>{$t('music_tracks')}</h2>
    <TrackList {tracks} layout="artist" {library} />
    {#if !source.complete && !source.failed}{#key source.items.length}<div use:whenNear={() => void source.more()}></div>{/key}{/if}
  </section>
{:else}
  <MusicState list={source} />
{/if}

<style>
  section { margin-top: 44px; }
  h2 { margin: 0 0 18px; font-size: 22px; font-weight: 800; letter-spacing: -0.02em; }
</style>
