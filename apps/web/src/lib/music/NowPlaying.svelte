<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import type { LyricLine } from './lyrics';
  import type { MusicTrack } from './queue';
  import { imagePreviewUrl } from '../catalog/image-url';
  import ReportButton from '../applications/ReportButton.svelte';
  import Icon from '../ui/Icon.svelte';
  import FavoriteButton from './FavoriteButton.svelte';
  import Lyrics from './Lyrics.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import MusicLinks from './MusicLinks.svelte';
  import MusicQueue from './MusicQueue.svelte';
  import TrackMenu from './TrackMenu.svelte';
  import { t } from '../i18n';

  export type Pane = 'cover' | 'lyrics' | 'queue';

  /** Full-screen player: the cover, with the lyrics or the queue beside it (or in its place on a phone). */
  let { track, pane = $bindable(), lyrics, lyricsLoading, position, error, onseek, onclose, timeline, transport, volume }: {
    track: MusicTrack; pane: Pane; lyrics: LyricLine[]; lyricsLoading: boolean; position: () => number; error: string;
    onseek: (time: number) => void; onclose: () => void; timeline: Snippet; transport: Snippet; volume: Snippet;
  } = $props();

  let dialog = $state<HTMLDialogElement>();
  $effect(() => { const node = dialog; untrack(() => { if (node && !node.open) node.showModal(); }); });
  const toggle = (next: Pane) => { pane = pane === next ? 'cover' : next; };
</script>

<dialog class="now-playing halo dark" class:split={pane !== 'cover'} bind:this={dialog} aria-label={$t('now_playing')} {onclose}>
  <div class="backdrop" aria-hidden="true">{#if track.coverUrl}{#key track.coverUrl}<img src={imagePreviewUrl(track.coverUrl, 320)} alt="" />{/key}{/if}</div>
  <header>
    <button type="button" class="icon" onclick={() => dialog?.close()} aria-label={$t('close_the_music_panel')}><Icon name="chevron-down" size={26} /></button>
    {#if !track.online}<ReportButton variant="player" trackId={track.id} title={track.title} positionSeconds={position()} context={{ engine: 'direct' }} />{/if}
  </header>

  <div class="stage">
    <section class="playing" aria-label={$t('music_player')}>
      <div class="art"><MusicArtwork src={track.coverUrl} label={track.album || track.title} width={1280} /></div>
      <div class="heading">
        <div class="copy"><h2>{track.title}</h2><p><MusicLinks {track} onnavigate={onclose} /></p></div>
        <FavoriteButton {track} size={24} />
        {#if !track.online}{#key track.id}<TrackMenu {track} queue={false} onnavigate={onclose} />{/key}{/if}
      </div>
      <div class="controls">
        {@render timeline()}
        {@render transport()}
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <div class="bottom">
          {@render volume()}
          <button type="button" class="icon" aria-pressed={pane === 'lyrics'} onclick={() => toggle('lyrics')} aria-label={$t('lyrics')} title={$t('lyrics')}><Icon name="lyrics" size={22} /></button>
          <button type="button" class="icon" aria-pressed={pane === 'queue'} onclick={() => toggle('queue')} aria-label={$t('queue_title')} title={$t('queue_title')}><Icon name="playlist" size={22} /></button>
        </div>
      </div>
    </section>
    {#if pane === 'lyrics'}<section class="pane">{#key track.id}<Lyrics lines={lyrics} loading={lyricsLoading} {position} {onseek} />{/key}</section>
    {:else if pane === 'queue'}<section class="pane scroll" aria-label={$t('queue_title')}><MusicQueue /></section>{/if}
  </div>
</dialog>

<style>
  :global(body:has(.now-playing[open])) { overflow: hidden; }
  .now-playing { width: 100vw; max-width: none; height: 100dvh; max-height: none; margin: 0; padding: 0; overflow: hidden; border: 0; background: #14161d; color: var(--tx); --mu: rgb(255 255 255 / 0.66); --pn: rgb(255 255 255 / 0.08); --pn-2: rgb(255 255 255 / 0.14); --pn-3: rgb(255 255 255 / 0.24); --side: clamp(24px, 5vw, 96px); }
  /* The TV layout zooms the page; like the video player, this screen keeps its own scale. */
  :global(:root[data-tv='true']) .now-playing { zoom: 0.75; }
  .now-playing[open] { display: flex; flex-direction: column; animation: rise 380ms var(--ease); }
  @keyframes rise { from { transform: translateY(6%); opacity: 0; } }

  .backdrop { position: absolute; inset: 0; z-index: -1; background: #14161d; overflow: hidden; }
  .backdrop img { width: 100%; height: 100%; object-fit: cover; filter: blur(90px) saturate(1.7) brightness(0.5); transform: scale(1.4); animation: appear 900ms ease; }
  .backdrop::after { content: ''; position: absolute; inset: 0; background: rgb(10 11 16 / 0.28); }
  @keyframes appear { from { opacity: 0; } }

  header { display: flex; flex: none; justify-content: space-between; padding: calc(12px + env(safe-area-inset-top, 0px)) 16px 0; }
  .icon { display: grid; place-items: center; flex: none; width: 46px; height: 46px; min-height: 46px; padding: 0; border: 0; border-radius: var(--r-md); background: none; color: var(--mu); cursor: pointer; }
  .icon:hover { background: var(--pn); color: var(--tx); }
  .icon[aria-pressed='true'] { background: rgb(255 255 255 / 0.9); color: #14161d; }

  .stage { display: grid; flex: 1; grid-template-columns: minmax(0, 1fr); align-items: center; justify-items: center; min-height: 0; padding: 0 var(--side) calc(24px + env(safe-area-inset-bottom, 0px)); }
  .playing { display: grid; gap: clamp(14px, 2.4dvh, 26px); justify-items: center; width: min(100%, max(52dvh, 340px)); max-width: 620px; }
  .art { width: 100%; aspect-ratio: 1; border-radius: var(--r-md); box-shadow: 0 30px 80px rgb(0 0 0 / 0.5); }
  .heading { display: flex; align-items: center; gap: 12px; width: 100%; min-width: 0; }
  .copy { flex: 1; min-width: 0; }
  h2 { margin: 0; font-size: clamp(20px, 1.7vw, 28px); font-weight: 800; letter-spacing: -0.02em; line-height: 1.25; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2; overflow: hidden; }
  .copy p { margin: 4px 0 0; overflow: hidden; font-size: clamp(15px, 1.2vw, 18px); font-weight: 600; color: var(--mu); text-overflow: ellipsis; white-space: nowrap; }
  .controls { display: grid; gap: clamp(8px, 1.6dvh, 18px); width: 100%; }
  .bottom { display: flex; align-items: center; gap: 8px; }
  .error { margin: 0; color: var(--err); font-size: 14px; font-weight: 600; text-align: center; }

  .pane { display: grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); width: 100%; height: 100%; min-height: 0; }
  .scroll { display: block; overflow-y: auto; overscroll-behavior: contain; padding: 8px 4px 24px; scrollbar-width: none; }
  .scroll::-webkit-scrollbar { display: none; }

  @media (min-width: 901px) {
    .split .stage { grid-template-columns: minmax(300px, 2fr) minmax(0, 3fr); gap: clamp(32px, 6vw, 120px); }
    .split .playing { width: min(100%, 50dvh + 40px); }
    .split .pane { max-width: 900px; justify-self: start; }
    .split .scroll { max-width: 560px; align-self: center; height: auto; max-height: 100%; }
  }
  @media (max-width: 900px) {
    .now-playing { --side: 24px; }
    .playing { align-content: space-evenly; width: min(100%, 520px); height: 100%; }
    .art { width: min(100%, 100dvh - 400px); }
    /* With a pane open the cover shrinks next to the title and the pane takes its place. */
    .split .stage { display: flex; flex-direction: column; align-items: stretch; }
    .split .playing { display: contents; }
    .split :is(.heading, .controls, .pane) { width: 100%; max-width: 620px; margin-inline: auto; }
    .split .art { position: absolute; top: calc(66px + env(safe-area-inset-top, 0px)); left: max(24px, calc(50% - 310px)); width: 56px; border-radius: var(--r-xs); box-shadow: none; }
    .split .heading { order: 1; flex: none; min-height: 72px; padding-left: 70px; }
    .split .pane { order: 2; flex: 1; height: auto; }
    .split .controls { order: 3; flex: none; padding-top: 8px; }
    .split h2 { font-size: 17px; -webkit-line-clamp: 1; line-clamp: 1; }
    .split .copy p { margin: 0; font-size: 14px; }
  }
  /* Low landscape screens: the cover, or the pane, goes beside the controls. */
  @media (max-height: 520px) and (orientation: landscape) {
    header { position: absolute; inset: 0 0 auto; z-index: 1; }
    .stage { padding-block: 12px; }
    .playing { display: grid; grid-template-columns: auto minmax(0, 1fr); align-content: center; column-gap: 32px; width: 100%; max-width: 760px; }
    .art { grid-row: 1 / 3; width: min(64dvh, 34vw); }
    .split .stage { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 24px; }
    .split .playing { display: grid; grid-template-columns: minmax(0, 1fr); }
    .split .art { display: none; }
    .split .heading { min-height: 0; padding-left: 0; }
  }
</style>
