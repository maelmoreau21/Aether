<script module lang="ts">
  /** Détermine synchronement l'état d'affichage (instantané si déjà connu/en cache). */
  export function resolvePosterPresentation(
    imageUrl: string,
    loadedUrl: string,
    instantUrl: string,
    isCachedAtUrlChange: boolean
  ): { loaded: boolean; instant: boolean } {
    if (!imageUrl) return { loaded: false, instant: false };
    const instant = isCachedAtUrlChange || instantUrl === imageUrl;
    return { loaded: instant || loadedUrl === imageUrl, instant };
  }
</script>

<script lang="ts">
  import { session } from '../auth/session';
  import { selectArtwork } from './artwork-selection';
  import { type Work, localizedTitle } from './api';
  import { locale, t } from '../i18n';
  import { historyByWorkId } from './watch-state';
  import { isResumable } from '../player/progress';
  import { serverPresentation } from '../config/presentation';
  import Icon from '../ui/Icon.svelte';
  import Menu from '../ui/Menu.svelte';
  import MenuItem from '../ui/MenuItem.svelte';
  import { swallowClick } from '../ui/menu';
  import PlaylistPicker from '../music/PlaylistPicker.svelte';
  import { imagePreviewUrl, isImageLoaded, markImageLoaded } from './image-url';
  import { tvLayout } from '../theme';
  import { fitArtwork } from '../ui/fit-artwork';
  import { goto } from '$app/navigation';
  import { markWatched } from './watch-state';
  import { quickPlay, readFavorite, toggleFavorite } from './quick-play';

  let failedUrls = $state<string[]>([]);
  let {
    work,
    href = '',
    showMetadata = true,
    eager = false,
    priority = 'auto'
  }: {
    work: Work;
    href?: string;
    showMetadata?: boolean;
    eager?: boolean;
    priority?: 'high' | 'auto' | 'low';
  } = $props();

  const displayTitle = $derived(localizedTitle(work, $locale));
  const artwork = $derived(selectArtwork(work, $session));
  // TV : landscape.jpg (16:9) dans les rails et grilles ; ailleurs folder.jpg (affiche).
  const landscapeUrl = $derived(artwork.landscape || artwork.backdrop);
  const wide = $derived($tvLayout && showMetadata && Boolean(landscapeUrl));
  const posterUrl = $derived(wide ? landscapeUrl : artwork.poster);
  const previewUrl = $derived(imagePreviewUrl(posterUrl, showMetadata ? 320 : 640));
  const hasCorePreview = $derived(
    Boolean(
      previewUrl &&
        posterUrl &&
        previewUrl !== posterUrl &&
        (/^\/api\/v1\/assets\/[^/]+\/image/.test(posterUrl) || /^\/api\/v1\/works\/[^/]+\/images\/[^/]+/.test(posterUrl))
    )
  );
  const imageUrl = $derived(
    (hasCorePreview ? [previewUrl] : [previewUrl, posterUrl ?? '']).find(url => url && !failedUrls.includes(url)) ?? ''
  );
  let imgElement = $state<HTMLImageElement | null>(null);
  let loadedUrl = $state('');
  let instantUrl = $state('');
  // Calculé uniquement lorsque `imageUrl` change : affiche immédiatement sans attendre onload/$effect.
  const cachedAtUrlChange = $derived(Boolean(imageUrl) && isImageLoaded(imageUrl));
  const posterVisual = $derived(
    resolvePosterPresentation(imageUrl, loadedUrl, instantUrl, cachedAtUrlChange)
  );

  $effect(() => {
    const url = imageUrl;
    if (!url) return;
    if (isImageLoaded(url)) {
      if (loadedUrl !== url) loadedUrl = url;
      if (instantUrl !== url) instantUrl = url;
      return;
    }
    if (imgElement && imgElement.complete && imgElement.naturalWidth > 0) {
      instantUrl = url;
      loadedUrl = url;
      markImageLoaded(url);
    }
  });

  function checkLoaded(node: HTMLImageElement) {
    if (node.complete && node.naturalWidth > 0 && imageUrl) {
      instantUrl = imageUrl;
      loadedUrl = imageUrl;
      markImageLoaded(imageUrl);
    }
  }

  const watchProgress = $derived($historyByWorkId.get(work.id));
  const isWatched = $derived(watchProgress?.watched ?? false);
  const progressRatio = $derived(
    watchProgress && isResumable(watchProgress, $serverPresentation) && watchProgress.duration > 0
      ? Math.min(100, Math.max(0, (watchProgress.position / watchProgress.duration) * 100))
      : 0
  );

  // Quick actions on hover: play, watched and favorite without opening the page.
  const play = quickPlay();
  const actions = $derived(Boolean(href) && showMetadata && !work.synthetic);
  const canMarkWatched = $derived(work.kind !== 'series');
  const isAdmin = $derived($session?.user.role === 'administrator');

  let favorite = $state<boolean | null>(null);
  let busy = $state<'' | 'play' | 'watched' | 'favorite'>('');
  let actionError = $state('');
  let menu = $state<Menu>();
  let menuOpen = $state(false);
  let metadataOpen = $state(false);
  let picking = $state(false);

  function prime() {
    if (actions && favorite === null && $session) {
      favorite = false;
      void readFavorite(work.id).then(value => (favorite = value)).catch(() => {});
    }
  }

  async function run(kind: 'play' | 'watched' | 'favorite', task: () => Promise<unknown>) {
    if (busy) return;
    busy = kind;
    actionError = '';
    try {
      await task();
    } catch (cause) {
      actionError = cause instanceof Error ? cause.message : $t('action_impossible');
    } finally {
      busy = '';
    }
  }

  // eslint-disable-next-line svelte/no-navigation-without-resolve -- href is resolved by the caller.
  const launch = () => run('play', () => (play ? play(work) : goto(href)));
  const toggleWatched = () => run('watched', () => markWatched(work.id, !isWatched));
  const toggleFav = () =>
    run('favorite', async () => {
      favorite = await toggleFavorite(work.id, $session?.csrfToken ?? '');
    });

  // Touch screens have no hover: a long press on the poster opens the same menu.
  let pressTimer: ReturnType<typeof setTimeout> | undefined;
  let touching = false;
  let origin = { x: 0, y: 0 };
  function pressStart(event: PointerEvent) {
    touching = event.pointerType !== 'mouse';
    if (!touching) return;
    const card = event.currentTarget as HTMLElement;
    origin = { x: event.clientX, y: event.clientY };
    clearTimeout(pressTimer);
    pressTimer = setTimeout(() => { swallowClick(); prime(); menu?.show(card); }, 480);
  }
  function pressMove(event: PointerEvent) {
    if (Math.hypot(event.clientX - origin.x, event.clientY - origin.y) > 10) clearTimeout(pressTimer);
  }
  const pressEnd = () => clearTimeout(pressTimer);
  $effect(() => pressEnd);
</script>

{#snippet posterContent()}
  <div class="poster">
    {#if imageUrl}
      <img
        bind:this={imgElement}
        class="poster-image"
        class:loaded={posterVisual.loaded}
        class:is-instant={posterVisual.instant}
        src={imageUrl}
        alt=""
        width="400"
        height="600"
        loading={eager ? 'eager' : 'lazy'}
        fetchpriority={priority}
        decoding="async"
        use:checkLoaded
        use:fitArtwork
        onload={() => {
          loadedUrl = imageUrl;
          markImageLoaded(imageUrl);
        }}
        onerror={() => {
          failedUrls = [...failedUrls.slice(-3), imageUrl];
        }}
      />
    {:else}
      <div class="poster-fallback" aria-hidden="true">
        <Icon name={work.kind === 'series' ? 'tv' : 'film'} size={34} />
        <span>{displayTitle}</span>
      </div>
    {/if}

    {#if actions}<div class="card-hover-overlay" aria-hidden="true"></div>{/if}

    {#if isWatched}
      <span class="watched-badge" title={$t('already_watched')}>
        <Icon name="check" size={14} />
        <span class="sr-only">{$t('already_watched')}</span>
      </span>
    {/if}
    {#if work.available === false}
      <span class="offline-badge">{$t('unavailable')}</span>
    {/if}
    {#if progressRatio > 0}
      <div
        class="poster-progress"
        role="progressbar"
        aria-label={$t('progress_of_2', { displayTitle })}
        aria-valuenow={Math.round(progressRatio)}
        aria-valuemin={0}
        aria-valuemax={100}
      >
        <span style:width={`${progressRatio}%`}></span>
      </div>
    {/if}
  </div>
{/snippet}

{#snippet metadataContent()}
  {#if showMetadata}
    <div class="metadata-block">
      <h3>{displayTitle}</h3>
      {#if work.year || work.rating}
        <p>
          {#if work.year}<span>{work.year}</span>{/if}
          {#if work.rating}<span class="rating"><Icon name="star" size={12} />{work.rating.toFixed(1)}</span>{/if}
        </p>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet posterBody()}
  {@render posterContent()}
  {@render metadataContent()}
{/snippet}

{#if href && actions}
  <!-- Buttons cannot live inside the link: they sit above the poster, beside it. -->
  <div
    class="card-shell has-actions"
    class:landscape={wide}
    class:has-menu-open={menuOpen}
    role="group"
    aria-label={displayTitle}
    onpointerenter={prime}
    onfocusin={prime}
  >
    <div class="poster-frame">
      <!-- eslint-disable svelte/no-navigation-without-resolve -- URL resolved by caller. -->
      <a
        class="media-card card-link poster-link"
        class:landscape={wide}
        {href}
        aria-label={$t('catalog_view', { displayTitle })}
        onpointerdown={pressStart}
        onpointermove={pressMove}
        onpointerup={pressEnd}
        onpointercancel={pressEnd}
        oncontextmenu={(event) => { if (touching) event.preventDefault(); }}
      >
        <!-- eslint-enable svelte/no-navigation-without-resolve -->
        {@render posterContent()}
      </a>

      <div class="quick-actions" class:menu-active={menuOpen}>
      <button
        type="button"
        class="quick-play"
        aria-label={$t('catalog_play', { displayTitle })}
        title={$t('play_action')}
        disabled={!!busy || work.available === false}
        onclick={(e) => {
          e.stopPropagation();
          e.preventDefault();
          launch();
        }}
      >
        <Icon name="play" size={28} />
      </button>

      <div class="quick-row">
        {#if canMarkWatched}
          <button
            type="button"
            class="quick-button"
            class:on={isWatched}
            aria-pressed={isWatched}
            aria-label={isWatched ? $t('mark_as_unwatched') : $t('mark_as_watched')}
            title={isWatched ? $t('mark_as_unwatched') : $t('mark_as_watched')}
            disabled={!!busy}
            onclick={(e) => {
              e.stopPropagation();
              e.preventDefault();
              toggleWatched();
            }}
          >
            <Icon name="check" size={18} />
          </button>
        {/if}

        <button
          type="button"
          class="quick-button heart"
          class:on={favorite === true}
          aria-pressed={favorite === true}
          aria-label={favorite ? $t('remove_from_favourites') : $t('add_to_favourites')}
          title={favorite ? $t('remove_from_favourites') : $t('add_to_favourites')}
          disabled={!!busy}
          onclick={(e) => {
            e.stopPropagation();
            e.preventDefault();
            toggleFav();
          }}
        >
          <Icon name="heart" size={18} />
        </button>

        <button
          type="button"
          class="quick-button more"
          class:on={menuOpen}
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          aria-label={$t('more_actions')}
          title={$t('more_actions')}
          onclick={(e) => {
            e.stopPropagation();
            e.preventDefault();
            menu?.toggle(e.currentTarget);
          }}
        >
          <Icon name="more-vertical" size={18} />
        </button>
      </div>

      {#if actionError}<p class="quick-error" role="alert">{actionError}</p>{/if}

      </div>
    </div>

    {#if showMetadata}
      <!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- URL resolved by caller. -->
      <a class="media-card card-link metadata-link" class:landscape={wide} {href} tabindex="-1" aria-hidden="true">
        {@render metadataContent()}
      </a>
    {/if}

    <Menu bind:this={menu} bind:open={menuOpen} label={$t('more_actions')} title={displayTitle} width={256} onclose={() => (picking = false)}>
      {#if picking}
        <PlaylistPicker id={work.id} onback={() => (picking = false)} />
      {:else}
        <MenuItem icon="play" disabled={work.available === false} onclick={launch}>{$t('play_action')}</MenuItem>
        {#if canMarkWatched}
          <MenuItem icon="check" onclick={toggleWatched}>{isWatched ? $t('mark_as_unwatched') : $t('mark_as_watched')}</MenuItem>
        {/if}
        <MenuItem icon="heart" fill={favorite === true} onclick={toggleFav}>{favorite ? $t('remove_from_favourites') : $t('add_to_favourites')}</MenuItem>
        <MenuItem icon="playlist" stay more onclick={() => (picking = true)}>{$t('add_to_playlist')}</MenuItem>
        <hr />
        <MenuItem icon="info" {href}>{$t('open_the_page')}</MenuItem>
        {#if isAdmin}<MenuItem icon="edit" onclick={() => (metadataOpen = true)}>{$t('edit_metadata')}</MenuItem>{/if}
      {/if}
    </Menu>
  </div>

  {#if metadataOpen && isAdmin}
    {#await import('./MetadataEditorModal.svelte') then { default: MetadataEditorModal }}
      <MetadataEditorModal
        {work}
        onclose={() => (metadataOpen = false)}
        onsaved={() => {
          metadataOpen = false;
          window.dispatchEvent(new CustomEvent('media-artwork-updated', { detail: { id: work.id } }));
        }}
      />
    {/await}
  {/if}
{:else if href}
  <!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- URL resolved by caller. -->
  <a class="media-card" class:landscape={wide} {href} aria-label={$t('catalog_view', { displayTitle })}>
    {@render posterBody()}
  </a>
{:else}
  <div class="media-card" class:landscape={wide}>
    {@render posterBody()}
  </div>
{/if}

<style>
  .media-card {
    display: block;
    min-width: 0;
    color: inherit;
    position: relative;
    text-decoration: none;
  }

  .poster {
    aspect-ratio: var(--artwork-ratio, 2 / 3);
    position: relative;
    overflow: hidden;
    background: var(--pn-2);
    border-radius: var(--r-md);
    transition: transform var(--t-slow) var(--ease), box-shadow var(--t-slow) ease;
  }

  .landscape .poster {
    aspect-ratio: var(--artwork-ratio, 16 / 9);
  }

  .poster img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
    transition: opacity var(--t-med) ease;
  }

  .poster img.loaded {
    opacity: 1;
  }

  .poster img.is-instant {
    transition: none;
  }

  .card-shell {
    position: relative;
    min-width: 0;
  }

  /* The long press belongs to the menu, not to the browser's own link preview. */
  .poster-link { -webkit-touch-callout: none; user-select: none; -webkit-user-select: none; }

  .poster-frame {
    position: relative;
    min-width: 0;
    transition: transform var(--t-slow) var(--ease);
  }

  .metadata-link {
    display: block;
    min-width: 0;
    color: inherit;
    text-decoration: none;
    outline: none;
  }

  @media (hover: hover) and (pointer: fine) {
    a.media-card:not(.poster-link):hover .poster,
    .has-actions:hover .poster-frame,
    .has-actions.has-menu-open .poster-frame {
      transform: translateY(-4px);
    }

    a.media-card:hover .poster,
    .has-actions:hover .poster,
    .has-actions.has-menu-open .poster {
      box-shadow: var(--shadow);
    }
  }

  a.media-card:focus-visible,
  .card-link:focus-visible {
    outline: none;
  }

  a.media-card:focus-visible .poster,
  .card-link:focus-visible .poster {
    outline: 2px solid var(--ac);
    outline-offset: 3px;
  }

  /* Shade on hover: Jellyfin-like dark overlay */
  .card-hover-overlay {
    position: absolute;
    inset: 0;
    background: radial-gradient(circle at 50% 50%, rgb(0 0 0 / 0.35), rgb(0 0 0 / 0.65));
    opacity: 0;
    transition: opacity var(--t-med) ease;
    pointer-events: none;
  }

  /* Quick actions container: sits directly over the poster */
  .quick-actions {
    position: absolute;
    inset: 0;
    pointer-events: none;
    opacity: 0;
    transition: opacity var(--t-med) ease;
    z-index: 3;
  }

  .has-actions:hover .card-hover-overlay,
  .has-actions:focus-within .card-hover-overlay,
  .has-actions.has-menu-open .card-hover-overlay,
  .has-actions:hover .quick-actions,
  .has-actions:focus-within .quick-actions,
  .quick-actions.menu-active {
    opacity: 1;
  }

  /* Touch screens and phone-width windows: plain card (three buttons are wider than it), tap opens the page */
  @media (hover: none), (max-width: 639px) {
    .has-actions:not(:has(:focus-visible)) .quick-actions {
      display: none;
    }
  }

  /* Centered Play Button */
  .quick-play {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: 60px;
    height: 60px;
    border-radius: 50%;
    background: rgb(0 0 0 / 0.65);
    border: 1px solid rgb(255 255 255 / 0.25);
    backdrop-filter: blur(8px);
    color: #fff;
    cursor: pointer;
    pointer-events: auto;
    display: grid;
    place-items: center;
    padding-left: 3px;
    box-shadow: 0 4px 20px rgb(0 0 0 / 0.5);
    transition: transform var(--t-fast) var(--ease), background var(--t-fast) ease, color var(--t-fast) ease, border-color var(--t-fast) ease;
  }

  .quick-play:hover:not(:disabled) {
    transform: translate(-50%, -50%) scale(1.1);
    background: var(--ac);
    color: var(--on-ac);
    border-color: var(--ac);
  }

  .quick-play:disabled {
    opacity: 0.5;
    cursor: wait;
  }

  .quick-play:focus-visible {
    outline: 2px solid var(--ac);
    outline-offset: 3px;
  }

  /* Bottom Actions Row */
  .quick-row {
    position: absolute;
    right: 10px;
    bottom: 10px;
    display: flex;
    align-items: center;
    gap: 8px;
    pointer-events: none;
    z-index: 4;
  }

  .quick-button {
    pointer-events: auto;
    width: 34px;
    height: 34px;
    border-radius: 50%;
    background: rgb(0 0 0 / 0.55);
    border: 1px solid rgb(255 255 255 / 0.2);
    backdrop-filter: blur(6px);
    color: #fff;
    cursor: pointer;
    display: grid;
    place-items: center;
    filter: drop-shadow(0 2px 4px rgb(0 0 0 / 0.7));
    transition: transform var(--t-fast) var(--ease), background var(--t-fast) ease, color var(--t-fast) ease, border-color var(--t-fast) ease;
  }

  .quick-button:hover:not(:disabled) {
    transform: scale(1.12);
    background: rgb(0 0 0 / 0.85);
    border-color: rgb(255 255 255 / 0.4);
  }

  .quick-button:disabled {
    opacity: 0.5;
    cursor: wait;
  }

  .quick-button:focus-visible {
    outline: 2px solid var(--ac);
    outline-offset: 2px;
  }

  .quick-button.on {
    color: var(--ac);
    border-color: var(--ac);
  }

  .quick-button.heart.on :global(svg) {
    fill: currentColor;
  }

  .quick-button.more.on {
    background: rgb(0 0 0 / 0.9);
    color: var(--ac);
    border-color: var(--ac);
  }

  .quick-error {
    position: absolute;
    left: 8px;
    right: 8px;
    top: 8px;
    margin: 0;
    padding: 4px 8px;
    border-radius: var(--r-xs);
    background: rgb(0 0 0 / 0.85);
    color: #ff6b6b;
    font-size: 12px;
    text-align: center;
    pointer-events: none;
    z-index: 6;
  }

  /* Repli typographique quand folder.jpg manque */
  .poster-fallback {
    display: flex;
    height: 100%;
    flex-direction: column;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
    padding: 14px;
    color: var(--mu);
    background: var(--bg-2);
    text-align: center;
  }

  .poster-fallback span {
    font-size: 15px;
    font-weight: 800;
    line-height: 1.15;
    letter-spacing: -0.01em;
    color: var(--tx);
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    overflow: hidden;
    text-align: center;
  }

  .watched-badge {
    position: absolute;
    top: 10px;
    right: 10px;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: var(--radius-sm);
    color: var(--on-media);
    background: rgb(6 8 14 / 0.6);
  }

  .offline-badge {
    position: absolute;
    bottom: 10px;
    left: 10px;
    right: 10px;
    padding: 6px;
    font-size: 11px;
    font-weight: 700;
    text-align: center;
    color: var(--on-media);
    background: rgb(6 8 14 / 0.75);
    border-radius: var(--r-xs);
  }

  .poster-progress {
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 10px;
    height: 4px;
    border-radius: 4px;
    overflow: hidden;
    background: rgb(255 255 255 / 0.25);
  }

  .poster-progress span {
    display: block;
    height: 100%;
    border-radius: 4px;
    background: var(--ac);
  }

  /* Centered metadata matching the user screenshot */
  .metadata-block {
    padding-top: 10px;
    text-align: center;
  }

  h3 {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    margin: 0;
    font-size: 14px;
    font-weight: 700;
    line-height: 1.3;
    color: var(--tx);
    overflow-wrap: anywhere;
    text-align: center;
    transition: color var(--t-fast) ease;
  }

  .has-actions:hover h3,
  a.media-card:hover h3,
  .metadata-link:hover h3 {
    color: var(--ac);
  }

  p {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin: 3px 0 0;
    color: var(--mu);
    font-size: 13px;
    text-align: center;
  }

  .rating {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--ac);
    font-weight: 800;
  }
</style>
