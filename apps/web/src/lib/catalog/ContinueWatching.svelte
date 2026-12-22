<script lang="ts">
  import { fitArtwork } from '../ui/fit-artwork';
  import { onMount } from 'svelte';
  import { resolve } from '$app/paths';
  import { session } from '../auth/session';
  import { history, loadHistory, markWatched } from './watch-state';
  import { isResumable, type Progress } from '../player/progress';
  import { serverPresentation } from '../config/presentation';
  import Icon from '../ui/Icon.svelte';
  import type { Work } from './api';
  import { selectArtwork } from './artwork-selection';
  import { imagePreviewUrl } from './image-url';
  import { t } from '../i18n';
  import { quickPlay } from './quick-play';
  let { works = [] }: { works?: Work[] } = $props();
  // Prefer episode still for episodes, then 16:9 landscape/backdrop/thumb, server-provided imageUrl, or poster.
  function thumbnail(item: Progress) {
    const work = works.find(work => work.id === (item.seriesId || item.workId));
    const artwork = selectArtwork(work, $session);
    return imagePreviewUrl(
      (item.kind === 'episode' ? item.thumbUrl : null) ||
        artwork.landscape ||
        artwork.backdrop ||
        artwork.thumb ||
        item.imageUrl ||
        artwork.poster,
      640
    );
  }
  let failedImages = $state<string[]>([]);
  // The centred play badge resumes playback in place; the rest of the card opens the title's page.
  const play = quickPlay();
  function resume(event: MouseEvent, item: Progress) {
    if (!play || !(event.target instanceof Element) || !event.target.closest('.play-btn-circle')) return;
    event.preventDefault();
    void play({ id: item.workId } as Work, item.position);
  }

  let error = $state('');
  let track = $state<HTMLDivElement>();
  let canScrollLeft = $state(false);
  let canScrollRight = $state(false);

  $effect(() => {
    if (!track) return;
    const resize = new ResizeObserver(updateScrollState);
    resize.observe(track);
    const content = new MutationObserver(updateScrollState);
    content.observe(track, { childList: true });
    updateScrollState();
    return () => { resize.disconnect(); content.disconnect(); };
  });

  onMount(() => {
    void loadHistory().catch(e => (error = e.message));
  });

  $effect(() => {
    if ($session) void loadHistory().catch(e => (error = e.message));
  });

  let hiding = $state<string[]>([]);
  // Netflix-style removal: resetting the saved position drops the title from this row on every client.
  async function hide(workId: string) {
    if (hiding.includes(workId)) return;
    hiding = [...hiding, workId];
    try { await markWatched(workId, false); } catch (e) { error = e instanceof Error ? e.message : String(e); }
    finally { hiding = hiding.filter(id => id !== workId); }
  }

  const continuing = $derived($history.filter(item => isResumable(item, $serverPresentation)));

  function updateScrollState() {
    if (!track) return;
    canScrollLeft = track.scrollLeft > 10;
    canScrollRight = track.scrollLeft + track.clientWidth < track.scrollWidth - 10;
  }

  function scroll(direction: 'left' | 'right') {
    if (!track) return;
    const distance = track.clientWidth * 0.75;
    track.scrollBy({
      left: direction === 'left' ? -distance : distance,
      behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth'
    });
  }
</script>

{#if error || continuing.length}
<section class="continue-shelf" aria-label={$t('continue_watching')}>
  <div class="shelf-header">
    <div class="title-group">
      <h2>{$t('resume')}</h2>
      {#if continuing.length > 0}
        <span class="count-badge">{continuing.length}</span>
      {/if}
    </div>

    {#if continuing.length > 2}
      <div class="carousel-nav">
        <button
          type="button"
          class="nav-arrow"
          disabled={!canScrollLeft}
          onclick={() => scroll('left')}
          aria-label={$t('scroll_left')}
        >
          <Icon name="chevron-left" size={18} />
        </button>
        <button
          type="button"
          class="nav-arrow"
          disabled={!canScrollRight}
          onclick={() => scroll('right')}
          aria-label={$t('scroll_right')}
        >
          <Icon name="chevron-right" size={18} />
        </button>
      </div>
    {/if}
  </div>

  {#if error}
    <div class="error-box" role="alert">
      <Icon name="alert" size={18} />
      <span>{error}</span>
      <button
        class="retry-btn"
        onclick={() => {
          error = '';
          void loadHistory().catch(e => (error = e.message));
        }}
      >
        {$t('request_retry')}
      </button>
    </div>
  {:else if !continuing.length}
    <div class="empty-state">
      <div class="empty-icon" aria-hidden="true">
        <Icon name="clock" size={28} />
      </div>
      <div class="empty-copy">
        <strong>{$t('no_sessions_in_progress')}</strong>
        <p>{$t('your_sessions_in_progress_will_appear')}</p>
      </div>
    </div>
  {:else}
    <div
      class="continue-list"
      bind:this={track}
      onscroll={updateScrollState}
    >
      {#each continuing as item (item.workId)}
        {@const image = thumbnail(item)}
        <div class="continue-item">
        <a
          class="continue-card"
          href={resolve(`${item.kind === 'episode' ? 'series/' : 'films/'}?work=${encodeURIComponent(item.seriesId ?? item.workId)}`)}
          aria-label={$t('catalog_resume', { title: item.title })}
          onclick={event => resume(event, item)}
        >
          <div class="card-thumb">
            {#if image && !failedImages.includes(image)}<img class="resume-image" src={image} alt="" width="640" height="360" loading="lazy" decoding="async" use:fitArtwork onerror={() => failedImages = [...failedImages, image]} />{/if}
            <div class="thumb-bg" aria-hidden="true">
              <span class="thumb-letter">{(item.title ?? 'M').charAt(0)}</span>
            </div>
            <div class="thumb-overlay" aria-hidden="true">
              <div class="play-btn-circle">
                <Icon name="play" size={18} />
              </div>
            </div>
            <div class="card-progress-track">
              <progress
                value={item.position}
                max={item.duration}
                aria-label={$t('catalog_progress_of', { title: item.title })}
              ></progress>
            </div>
          </div>

          <div class="card-info">
            <div class="card-header-row">
              <span class="card-kind-badge">
                {item.kind === 'episode' ? 'ÉPISODE' : 'FILM'}
              </span>
              <span class="card-time-remaining">
                {$t('min_left', { value: Math.max(1, Math.round((item.duration - item.position) / 60)) })}
              </span>
            </div>
            <strong>{item.title}</strong>
            <span class="card-position-text">
              {$t('position_of_duration_min', { position: Math.floor(item.position / 60), duration: Math.ceil(item.duration / 60) })}
            </span>
          </div>
        </a>
        <button
          type="button"
          class="hide-btn"
          disabled={hiding.includes(item.workId)}
          title={$t('catalog_hide_from_continue', { title: item.title })}
          aria-label={$t('catalog_hide_from_continue', { title: item.title })}
          onclick={() => hide(item.workId)}
        ><Icon name="close" size={14} /></button>
        </div>
      {/each}
    </div>
  {/if}
</section>
{/if}

<style>
  .resume-image { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; z-index: 1; }
  .thumb-overlay, .card-progress-track { z-index: 2; }
  .continue-shelf { margin: 0; }

  .shelf-header { display: flex; align-items: center; justify-content: space-between; gap: 16px; margin-bottom: 14px; }
  .title-group { display: flex; align-items: baseline; gap: 10px; }
  h2 { margin: 0; font-size: 24px; font-weight: 800; letter-spacing: -0.02em; color: var(--tx); }
  .count-badge { font-size: 14px; font-weight: 600; color: var(--mu); }

  .carousel-nav { display: flex; gap: 6px; }
  .nav-arrow { display: grid; place-items: center; width: 36px; height: 36px; border: 0; border-radius: var(--r-sm); background: var(--pn); color: var(--tx); }
  .nav-arrow:hover:not(:disabled) { background: var(--pn-2); }
  .nav-arrow:disabled { opacity: 0.35; cursor: default; }

  .error-box { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; padding: 14px 16px; border-radius: var(--r-md); background: var(--err-soft); color: var(--err); font-size: 14px; font-weight: 600; }
  .retry-btn { margin-left: auto; height: 36px; padding: 0 14px; border: 0; border-radius: var(--r-sm); background: var(--pn-2); color: var(--tx); font-weight: 700; }

  .empty-state { display: flex; align-items: center; gap: 16px; padding: 20px; border-radius: var(--r-lg); background: var(--bg-2); }
  .empty-icon { display: grid; place-items: center; width: 52px; height: 52px; border-radius: var(--r-md); background: var(--pn-2); color: var(--mu); flex: none; }
  .empty-copy strong { display: block; font-size: 15px; font-weight: 800; color: var(--tx); }
  .empty-copy p { margin: 4px 0 0; font-size: 14px; color: var(--mu); }

  .continue-list {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: calc((100% - 2 * 16px) / 3);
    gap: 16px;
    overflow-x: auto;
    scroll-snap-type: x mandatory;
    scroll-behavior: smooth;
    scrollbar-width: none;
    padding: 4px 2px 8px;
  }

  .continue-list::-webkit-scrollbar { display: none; }

  /* landscape.jpg : carte 16:9 avec progression intégrée */
  .continue-card {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 10px;
    border-radius: var(--r-lg);
    background: var(--pn);
    scroll-snap-align: start;
    min-width: 0;
    transition: background-color var(--t-fast) ease, transform var(--t-med) var(--ease);
  }

  @media (hover: hover) and (pointer: fine) {
    .continue-card:hover { background: var(--pn-2); transform: translateY(-2px); }
  }

  .continue-item { position: relative; display: flex; min-width: 0; scroll-snap-align: start; }
  .continue-item > .continue-card { flex: 1; min-width: 0; }
  .hide-btn {
    position: absolute; top: 16px; right: 16px; z-index: 3;
    display: grid; place-items: center; width: 30px; height: 30px;
    border: none; border-radius: 50%; cursor: pointer;
    background: color-mix(in srgb, var(--bg) 72%, transparent); color: var(--tx);
    opacity: 0; transition: opacity .15s ease;
  }
  .continue-item:hover .hide-btn, .hide-btn:focus-visible { opacity: 1; }
  .hide-btn:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .hide-btn:disabled { cursor: progress; }
  @media (hover: none) { .hide-btn { opacity: 1; } }

  .continue-card:focus-visible { outline: 2px solid var(--ac); outline-offset: 3px; }

  .card-thumb {
    position: relative;
    aspect-ratio: var(--artwork-ratio, 16 / 9);
    overflow: hidden;
    border-radius: var(--r-md);
    background: var(--bg-2);
  }

  .thumb-bg { position: absolute; inset: 0; display: grid; place-items: center; }
  .thumb-letter { font-size: 56px; font-weight: 800; color: var(--mu-2); opacity: 0.5; }

  .thumb-overlay {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgb(6 8 14 / 0.3);
    opacity: 0;
    transition: opacity var(--t-med) ease;
  }

  .continue-card:hover .thumb-overlay, .continue-card:focus-visible .thumb-overlay { opacity: 1; }
  /* Touch screens have no hover: keep the play badge visible so tapping it is a deliberate choice. */
  @media (hover: none) { .thumb-overlay { opacity: 1; background: transparent; } }

  .play-btn-circle {
    display: grid;
    place-items: center;
    width: 52px;
    height: 52px;
    border-radius: var(--r-lg);
    background: var(--on-media);
    color: #0b0e18;
    cursor: pointer;
    transition: transform var(--t-fast) var(--ease);
  }
  .play-btn-circle:hover { transform: scale(1.08); }

  .card-progress-track {
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 10px;
    height: 4px;
    border-radius: 4px;
    overflow: hidden;
    background: rgb(255 255 255 / 0.25);
  }

  progress { display: block; width: 100%; height: 100%; appearance: none; border: none; background: transparent; }
  progress::-webkit-progress-bar { background: transparent; }
  progress::-webkit-progress-value { background: var(--ac); border-radius: 4px; }
  progress::-moz-progress-bar { background: var(--ac); border-radius: 4px; }

  .card-info { padding: 0 6px 6px; display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .card-header-row { display: flex; align-items: center; gap: 8px; font-size: 12px; }
  .card-kind-badge { font-weight: 700; letter-spacing: 0.06em; color: var(--mu); }
  .card-time-remaining { margin-left: auto; font-weight: 600; color: var(--mu); }
  .card-info strong { font-size: 16px; font-weight: 800; color: var(--tx); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .card-position-text { font-size: 13px; color: var(--mu); font-variant-numeric: tabular-nums; }

  @media (max-width: 1023px) {
    .continue-list { grid-auto-columns: 46%; }
  }

  @media (max-width: 640px) {
    .continue-list { grid-auto-columns: 82%; gap: 12px; }
    .carousel-nav { display: none; }
    h2 { font-size: 21px; }
  }

  @media (prefers-reduced-motion: reduce) {
    .continue-list { scroll-behavior: auto; }
  }
</style>
