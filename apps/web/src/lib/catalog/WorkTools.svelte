<script lang="ts">
  import ImageManager from './ImageManager.svelte';
  import ReportButton from '../applications/ReportButton.svelte';
  import IdentifyModal from './IdentifyModal.svelte';
  import MetadataEditorModal from './MetadataEditorModal.svelte';
  import SubtitleDownloads from './SubtitleDownloads.svelte';
  import WatchPartyModal from '../syncplay/WatchPartyModal.svelte';
  import SegmentsDialog from './SegmentsDialog.svelte';
  import { session } from '../auth/session';
  import { playbackIds, type Work } from './api';
  import type { Media } from '../player/types';
  import { copyText } from '../ui/copy-text';
  import Icon from '../ui/Icon.svelte';
  import Menu from '../ui/Menu.svelte';
  import MenuItem from '../ui/MenuItem.svelte';
  import PlaylistPicker from '../music/PlaylistPicker.svelte';
  import { t } from '../i18n';
  import { watchTogetherEnabled } from '../config/presentation';
  import { startWatchParty } from '../syncplay/launch';
  import { fetchAssetDetails, type AssetDetails } from './media-details';
  import WorkInfoModal from './WorkInfoModal.svelte';

  let {
    work,
    selectedMedia,
    onSegments,
    compact = false
  }: {
    work: Work;
    selectedMedia?: Media;
    /** Episode rows open the season's segment editor instead of the episode's own dialog. */
    onSegments?: () => void;
    /** A row of a list keeps a single button: everything is in its menu. */
    compact?: boolean;
  } = $props();

  let imagesOpen = $state(false);
  let imagesChanged = $state(false);
  let metadataOpen = $state(false);
  let identifyOpen = $state(false);
  let subtitlesOpen = $state(false);
  let infoOpen = $state(false);
  let playlistMenu = $state<Menu>();
  let playlistOpen = $state(false);
  let menu = $state<Menu>();
  let menuOpen = $state(false);
  let picking = $state(false);
  let watchPartyOpen = $state(false);
  let segmentsOpen = $state(false);

  let copiedKey = $state('');
  let detailsById = $state<Record<string, { status: 'loading' | 'ready' | 'error'; data?: AssetDetails; error?: string }>>({});
  let detailsController: AbortController | null = null;

  const isAdmin = $derived($session?.user.role === 'administrator');

  // Every indexed file of this work (versions and multi-Node copies), selected one included.
  const assetIds = $derived.by(() => {
    const ids = playbackIds(work);
    return selectedMedia && !ids.includes(selectedMedia.id) ? [selectedMedia.id, ...ids] : ids;
  });

  function openInfo() {
    infoOpen = true;
    void loadDetails();
  }

  function closeInfo() {
    infoOpen = false;
    detailsController?.abort();
    detailsController = null;
  }

  async function loadDetails(only?: string) {
    if (!only) detailsController?.abort();
    const controller = only && detailsController ? detailsController : new AbortController();
    detailsController = controller;
    const ids = only ? [only] : assetIds.filter(id => detailsById[id]?.status !== 'ready');
    for (const id of ids) detailsById[id] = { status: 'loading' };
    await Promise.all(ids.map(async id => {
      try {
        const data = await fetchAssetDetails(id, controller.signal);
        if (!controller.signal.aborted) detailsById[id] = { status: 'ready', data };
      } catch (cause) {
        if (!controller.signal.aborted) detailsById[id] = { status: 'error', error: cause instanceof Error ? cause.message : $t('information_unavailable') };
      }
    }));
  }

  async function copyValue(key: string, text: string) {
    if (!await copyText(text)) return;
    copiedKey = key;
    setTimeout(() => { if (copiedKey === key) copiedKey = ''; }, 2000);
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      if (infoOpen) closeInfo();
      if (metadataOpen) metadataOpen = false;
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

{#if watchPartyOpen && $watchTogetherEnabled}
  <WatchPartyModal
    mediaId={work.id}
    mediaTitle={work.title}
    onClose={() => (watchPartyOpen = false)}
    onJoinParty={(partyId) => {
      watchPartyOpen = false;
      startWatchParty({ partyId, workId: work.id });
    }}
  />
{/if}

{#if imagesOpen}
  <ImageManager
    title={work.title}
    workId={work.id}
    onclose={() => {
      imagesOpen = false;
      if (imagesChanged) {
        imagesChanged = false;
        window.dispatchEvent(new CustomEvent('media-artwork-updated', { detail: { id: work.id } }));
      }
    }}
    onchanged={async () => { imagesChanged = true; }}
  />
{/if}

{#if identifyOpen && isAdmin}
  <IdentifyModal
    {work}
    onclose={() => (identifyOpen = false)}
    onsaved={() => {
      window.dispatchEvent(new CustomEvent('media-artwork-updated', { detail: { id: work.id } }));
      window.location.reload();
    }}
  />
{/if}

{#if segmentsOpen && isAdmin}
  <SegmentsDialog {work} assetId={selectedMedia?.id ?? null} onclose={() => (segmentsOpen = false)} />
{/if}

{#if subtitlesOpen && isAdmin}
  <SubtitleDownloads {work} {selectedMedia} onclose={() => (subtitlesOpen = false)} />
{/if}

<div class="work-tools">
  {#if !compact}
    <ReportButton workId={work.id} title={work.title} />
    <button
      type="button"
      class="tool-btn"
      aria-label={$t('add_to_playlist')}
      title={$t('add_to_playlist')}
      aria-haspopup="menu"
      aria-expanded={playlistOpen}
      onclick={event => playlistMenu?.toggle(event.currentTarget)}
    >
      <Icon name="plus" size={20} />
    </button>
    <Menu bind:this={playlistMenu} bind:open={playlistOpen} label={$t('add_to_playlist')} align="start" width={300}>
      <PlaylistPicker id={work.id} />
    </Menu>
  {/if}

  <button
    type="button"
    class="tool-btn"
    aria-label={$t('more_actions')}
    title={$t('media_options')}
    aria-haspopup="menu"
    aria-expanded={menuOpen}
    onclick={event => menu?.toggle(event.currentTarget)}
  >
    <Icon name="more" size={20} />
  </button>
  <Menu bind:this={menu} bind:open={menuOpen} label={$t('media_options')} title={work.title} align="start" width={280} onclose={() => (picking = false)}>
    {#if picking}
      <PlaylistPicker id={work.id} onback={() => (picking = false)} />
    {:else}
      {#if $watchTogetherEnabled}<MenuItem icon="users" onclick={() => (watchPartyOpen = true)}>{$t('watch_together')}</MenuItem>{/if}
      {#if compact}<MenuItem icon="playlist" stay more onclick={() => (picking = true)}>{$t('add_to_playlist')}</MenuItem>{/if}
      <MenuItem icon="info" onclick={openInfo}>{$t('media_information')}</MenuItem>
      {#if isAdmin}
        <hr />
        <p class="menu-group">{$t('media_management')}</p>
        <MenuItem icon="edit" onclick={() => (metadataOpen = true)}>{$t('edit_metadata')}</MenuItem>
        <MenuItem icon="image" onclick={() => (imagesOpen = true)}>{$t('edit_artwork')}</MenuItem>
        <MenuItem icon="search" onclick={() => (identifyOpen = true)}>{$t('identify_media')}</MenuItem>
        {#if work.kind !== 'series' && !work.synthetic}
          <MenuItem icon="captions" onclick={() => (subtitlesOpen = true)}>{$t('search_subtitles')}</MenuItem>
        {/if}
        {#if !work.synthetic && (work.kind === 'series' ? (work.seasons?.length ?? 0) > 0 : assetIds.length > 0)}
          <MenuItem icon="film" onclick={() => { if (onSegments) onSegments(); else segmentsOpen = true; }}>{onSegments ? $t('segment_edit_episode') : $t('segments_tab')}</MenuItem>
        {/if}
      {/if}
    {/if}
  </Menu>
</div>

<!-- Modal: Informations média (fichiers par version : Media Node, chemin, pistes, conteneur) -->
{#if infoOpen}
  <WorkInfoModal {work} {selectedMedia} {copiedKey} {detailsById} {assetIds} {closeInfo} copyText={copyValue} {loadDetails} />
{/if}

<!-- Modal: Modifier les métadonnées (Admin) -->
{#if metadataOpen && isAdmin}
  <MetadataEditorModal
    {work}
    onclose={() => (metadataOpen = false)}
    onsaved={() => {
      window.location.reload();
    }}
  />
{/if}

<style>
  .work-tools { display: inline-flex; align-items: center; gap: 10px; vertical-align: middle; }

  /* Same icon button as the hero action row. */
  .tool-btn {
    display: inline-grid;
    place-items: center;
    width: 44px;
    height: 44px;
    min-height: 44px;
    box-sizing: border-box;
    padding: 0;
    border: 1px solid transparent;
    border-radius: var(--r-md);
    background: var(--pn);
    color: var(--tx);
    cursor: pointer;
    transition: background-color var(--t-fast) var(--ease), transform var(--t-fast) var(--ease);
  }
  .tool-btn:hover { background: var(--pn-2); }
  .tool-btn:active { transform: scale(0.98); }
  .tool-btn:focus-visible { outline: 2px solid var(--ac); outline-offset: 3px; }
  .tool-btn[aria-expanded='true'] { background: var(--pn-3); }
</style>
