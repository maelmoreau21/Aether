<script lang="ts">
  import { type Work } from './api';
  import type { Media } from '../player/types';
  import Icon from '../ui/Icon.svelte';
  import { containerLabel } from '../player/track-labels';
  import LanguageLabel from '../ui/LanguageLabel.svelte';
  import { t, fmt } from '../i18n';
  import { audioSummary, codecLabel, formatBitrate, formatBytes, formatDuration, formatMediaDetailsForCopy, groupTracks, nodeKindLabel, nodeStatusLabel, trackRoles, versionLabel, videoSummary, type AssetDetails } from './media-details';

  let { work, selectedMedia, copiedKey, detailsById, assetIds, closeInfo, copyText, loadDetails }: { work: Work; selectedMedia: Media | undefined; copiedKey: string; detailsById: Record<string, { status: 'loading' | 'ready' | 'error'; data?: AssetDetails; error?: string }>; assetIds: string[]; closeInfo: () => void; copyText: (key: string, text: string) => void; loadDetails: (id: string) => void } = $props();
</script>

<div class="modal-overlay" role="dialog" aria-modal="true" aria-labelledby="media-info-title">
  <button
    type="button"
    class="modal-backdrop-click"
    aria-label={$t('close_the_window')}
    tabindex="-1"
    onclick={closeInfo}
  ></button>
  <div class="modal-card wide info-card">
    <div class="modal-header">
      <div class="modal-title-group">
        <Icon name="info" size={20} />
        <h3 id="media-info-title">{$t('media_information')}</h3>
      </div>
      <button
        type="button"
        class="close-modal-btn"
        aria-label={$t('close')}
        onclick={closeInfo}
      >
        <Icon name="close" size={18} />
      </button>
    </div>

    <div class="modal-body info-body">
      {#if assetIds.length === 0}
        <p class="info-note">
          {work.kind === 'series'
            ? $t('files_are_described_episode_by_episode')
            : $t('no_indexed_file_is_available_for')}
        </p>
      {:else if assetIds.length > 1}
        <p class="info-note">{$t('files_available_for_this_media_item', { count: assetIds.length })}</p>
      {/if}

      {#each assetIds as id, position (id)}
        {@const entry = detailsById[id]}
        {@const info = entry?.data}
        <details class="version-card" open={id === (assetIds.includes(selectedMedia?.id ?? '') ? selectedMedia?.id : assetIds[0])}>
          <summary>
            <span class="version-title">{versionLabel(info, position)}</span>
            {#if id === selectedMedia?.id && assetIds.length > 1}<span class="tag-status online">{$t('selected')}</span>{/if}
            {#if info}
              {@const status = nodeStatusLabel(info.node.status)}
              <span class="version-node"><Icon name="server" size={14} />{info.node.name}<span class="status-dot {status.tone}" role="img" aria-label={status.label}></span></span>
            {/if}
          </summary>

          {#if !entry || entry.status === 'loading'}
            <p class="info-note" role="status">{$t('loading_file_information')}</p>
          {:else if entry.status === 'error'}
            <div class="info-error-row" role="alert">
              <span>{entry.error}</span>
              <button type="button" class="btn small outline-btn" onclick={() => void loadDetails(id)}>{$t('request_retry')}</button>
            </div>
          {:else if info}
            {@const status = nodeStatusLabel(info.node.status)}
            {@const groups = groupTracks(info.tracks)}
            <div class="version-body">
              <div class="version-actions">
                <button
                  type="button"
                  class="copy-btn"
                  aria-label={$t('copy_media_info')}
                  onclick={() => copyText(`all-${id}`, formatMediaDetailsForCopy(info, position, work.title))}
                >
                  <Icon name={copiedKey === `all-${id}` ? 'check' : 'copy'} size={14} />
                  <span>{copiedKey === `all-${id}` ? $t('media_info_copied') : $t('copy_media_info')}</span>
                </button>
              </div>
              <section class="info-section" aria-label={$t('file_location')}>
                <h4>{$t('file_location')}</h4>
                <dl class="info-grid">
                  <div class="info-item">
                    <dt class="info-label">{$t('media_node')}</dt>
                    <dd class="info-value">
                      {info.node.name}
                      <span class="tag-status {status.tone}">{status.label}</span>
                      <span class="info-sub">{nodeKindLabel(info.node.kind)} · <code>{info.node.id}</code>{info.node.version ? ` · v${info.node.version}` : ''}</span>
                    </dd>
                  </div>
                  <div class="info-item">
                    <dt class="info-label">{$t('library')}</dt>
                    <dd class="info-value">{info.library.name}</dd>
                  </div>
                  {#if info.pathsVisible && info.file.absolutePath}
                    <div class="info-item full">
                      <dt class="info-label">{$t('path_on_the_media_node')}</dt>
                      <dd class="info-value path-row">
                        <code class="path">{info.file.absolutePath}</code>
                        <button type="button" class="copy-btn" aria-label={$t('copy_full_path')} onclick={() => copyText(`abs-${id}`, info.file.absolutePath ?? '')}>
                          <Icon name={copiedKey === `abs-${id}` ? 'check' : 'copy'} size={14} />
                          <span>{copiedKey === `abs-${id}` ? 'Copié' : 'Copier'}</span>
                        </button>
                      </dd>
                    </div>
                    <div class="info-item full">
                      <dt class="info-label">{$t('path_in_the_library')}</dt>
                      <dd class="info-value path-row">
                        <code class="path">{info.file.relativePath}</code>
                        <button type="button" class="copy-btn" aria-label={$t('copy_relative_path')} onclick={() => copyText(`rel-${id}`, info.file.relativePath ?? '')}>
                          <Icon name={copiedKey === `rel-${id}` ? 'check' : 'copy'} size={14} />
                          <span>{copiedKey === `rel-${id}` ? 'Copié' : 'Copier'}</span>
                        </button>
                      </dd>
                      <span class="info-sub">{$t('library_root')} <code>{info.file.libraryRoot}</code></span>
                    </div>
                  {:else}
                    <div class="info-item full">
                      <dt class="info-label">{$t('path')}</dt>
                      <dd class="info-value muted">{$t('admin_only_path')}</dd>
                    </div>
                  {/if}
                  {#if !info.available}
                    <div class="info-item full"><dd class="info-value info-error">{$t('missing_file')}</dd></div>
                  {/if}
                </dl>
              </section>

              <section class="info-section" aria-label={$t('video_tracks')}>
                <h4>{$t('catalog_video', { count: groups.video.length })}</h4>
                <ul class="track-list">
                  {#each groups.video as track (track.index)}
                    <li class="track-row">
                      <div class="track-head">
                        <span class="track-index">#{track.index}</span>
                        <strong>{codecLabel(track)}</strong>
                        {#if track.title}<span class="track-title">{track.title}</span>{/if}
                      </div>
                      <div class="track-chips">
                        {#each videoSummary(track) as part (part)}<span class="track-chip">{part}</span>{/each}
                        {#each trackRoles(track.disposition) as role (role)}<span class="track-chip role">{role}</span>{/each}
                      </div>
                    </li>
                  {:else}
                    <li class="track-row muted">{$t('no_video_track_analysed')}</li>
                  {/each}
                </ul>
              </section>

              <section class="info-section" aria-label={$t('audio_tracks')}>
                <h4>{$t('catalog_audio', { value: groups.audio.length + info.externalAudio.length })}</h4>
                <ul class="track-list">
                  {#each groups.audio as track (track.index)}
                    <li class="track-row">
                      <div class="track-head">
                        <span class="track-index">#{track.index}</span>
                        <LanguageLabel language={track.language ?? 'und'} />
                        <strong>{codecLabel(track)}</strong>
                        {#if track.title}<span class="track-title">{track.title}</span>{/if}
                      </div>
                      <div class="track-chips">
                        {#each audioSummary(track) as part (part)}<span class="track-chip">{part}</span>{/each}
                        {#each trackRoles(track.disposition) as role (role)}<span class="track-chip role">{role}</span>{/each}
                      </div>
                    </li>
                  {/each}
                  {#each info.externalAudio as audio, index (index)}
                    <li class="track-row">
                      <div class="track-head">
                        <span class="track-index">{$t('external')}</span>
                        <LanguageLabel language={audio.language} />
                        {#if audio.track}<strong>{codecLabel(audio.track)}</strong>{/if}
                      </div>
                      <div class="track-chips">
                        {#if audio.track}{#each audioSummary(audio.track) as part (part)}<span class="track-chip">{part}</span>{/each}{/if}
                        <span class="track-chip">{formatBytes(audio.size)}</span>
                        {#if audio.offsetSeconds}<span class="track-chip">{$t('audio_offset_chip', { value: $fmt.number(audio.offsetSeconds) })}</span>{/if}
                      </div>
                      {#if audio.absolutePath}<code class="path small">{audio.absolutePath}</code>{/if}
                    </li>
                  {/each}
                  {#if groups.audio.length + info.externalAudio.length === 0}
                    <li class="track-row muted">{$t('no_audio_track_analysed')}</li>
                  {/if}
                </ul>
              </section>

              <section class="info-section" aria-label={$t('subtitle_tracks_info')}>
                <h4>{$t('catalog_subtitles', { value: groups.subtitle.length + info.externalSubtitles.length })}</h4>
                <ul class="track-list">
                  {#each groups.subtitle as track (track.index)}
                    <li class="track-row">
                      <div class="track-head">
                        <span class="track-index">#{track.index}</span>
                        <LanguageLabel language={track.language ?? 'und'} />
                        <strong>{codecLabel(track)}</strong>
                        {#if track.title}<span class="track-title">{track.title}</span>{/if}
                      </div>
                      {#if trackRoles(track.disposition).length}
                        <div class="track-chips">
                          {#each trackRoles(track.disposition) as role (role)}<span class="track-chip role">{role}</span>{/each}
                        </div>
                      {/if}
                    </li>
                  {/each}
                  {#each info.externalSubtitles as subtitle, index (index)}
                    <li class="track-row">
                      <div class="track-head">
                        <span class="track-index">{subtitle.origin === 'downloaded' ? 'Téléchargé' : 'Externe'}</span>
                        <LanguageLabel language={subtitle.language} />
                        {#if subtitle.sourceFormat}<strong>{subtitle.sourceFormat.toUpperCase()}</strong>{/if}
                        {#if subtitle.label}<span class="track-title">{subtitle.label}</span>{/if}
                      </div>
                      {#if subtitle.forced || subtitle.sdh}
                        <div class="track-chips">
                          {#if subtitle.forced}<span class="track-chip role">{$t('forced')}</span>{/if}
                          {#if subtitle.sdh}<span class="track-chip role">{$t('hard_of_hearing_sdh')}</span>{/if}
                        </div>
                      {/if}
                    </li>
                  {/each}
                  {#if groups.subtitle.length + info.externalSubtitles.length === 0}
                    <li class="track-row muted">{$t('no_subtitles')}</li>
                  {/if}
                </ul>
              </section>

              {#if groups.other.length}
                <section class="info-section" aria-label={$t('other_streams')}>
                  <h4>{$t('catalog_other_streams', { count: groups.other.length })}</h4>
                  <ul class="track-list">
                    {#each groups.other as track (track.index)}
                      <li class="track-row">
                        <div class="track-head">
                          <span class="track-index">#{track.index}</span>
                          <strong>{codecLabel(track)}</strong>
                          <span class="track-title">{track.codecType ?? 'flux'}{track.title ? ` · ${track.title}` : ''}</span>
                        </div>
                      </li>
                    {/each}
                  </ul>
                </section>
              {/if}

              <section class="info-section" aria-label={$t('container_and_technical_details')}>
                <h4>{$t('container_and_technical_details')}</h4>
                <dl class="info-grid">
                  <div class="info-item">
                    <dt class="info-label">{$t('container')}</dt>
                    <dd class="info-value">
                      {containerLabel(info.file.mime)}
                      {#if info.container.formatLongName}<span class="info-sub">{info.container.formatLongName}{info.container.formatName ? ` (${info.container.formatName})` : ''}</span>{/if}
                    </dd>
                  </div>
                  <div class="info-item">
                    <dt class="info-label">{$t('size')}</dt>
                    <dd class="info-value">{formatBytes(info.file.size)}</dd>
                  </div>
                  <div class="info-item">
                    <dt class="info-label">{$t('sched_duration')}</dt>
                    <dd class="info-value">{formatDuration(info.container.durationSeconds) ?? '—'}</dd>
                  </div>
                  <div class="info-item">
                    <dt class="info-label">{$t('overall_bitrate')}</dt>
                    <dd class="info-value">{formatBitrate(info.container.bitRate) ?? '—'}</dd>
                  </div>
                  <div class="info-item">
                    <dt class="info-label">{$t('chapters')}</dt>
                    <dd class="info-value">{info.chapterCount || 'Aucun'}</dd>
                  </div>
                  {#if info.file.modifiedAt}
                    <div class="info-item">
                      <dt class="info-label">{$t('modified_on')}</dt>
                      <dd class="info-value">{$fmt.dateTime(info.file.modifiedAt)}</dd>
                    </div>
                  {/if}
                  <div class="info-item">
                    <dt class="info-label">{$t('mime_type')}</dt>
                    <dd class="info-value"><code>{info.file.mime}</code></dd>
                  </div>
                  <div class="info-item full">
                    <dt class="info-label">{$t('file_identifier')}</dt>
                    <dd class="info-value path-row">
                      <code class="path">{info.assetId}</code>
                      <button type="button" class="copy-btn" aria-label={$t('copy_the_file_identifier')} onclick={() => copyText(`asset-${id}`, info.assetId)}>
                        <Icon name={copiedKey === `asset-${id}` ? 'check' : 'copy'} size={14} />
                        <span>{copiedKey === `asset-${id}` ? 'Copié' : 'Copier'}</span>
                      </button>
                    </dd>
                  </div>
                </dl>
              </section>
            </div>
          {/if}
        </details>
      {/each}

      <section class="info-section" aria-label={$t('catalogue_and_provenance')}>
        <h4>{$t('catalogue_and_provenance')}</h4>
        <dl class="info-grid">
          <div class="info-item">
            <dt class="info-label">{$t('metadata_provenance')}</dt>
            <dd class="info-value">{work.metadataProvenance === 'nfo' ? $t('local_nfo_file') : $t('automatic_indexing')}</dd>
          </div>
          {#if work.addedAt}
            <div class="info-item">
              <dt class="info-label">{$t('added_on')}</dt>
              <dd class="info-value">{$fmt.date(work.addedAt)}</dd>
            </div>
          {/if}
          {#if work.premiered}
            <div class="info-item">
              <dt class="info-label">{$t('first_aired')}</dt>
              <dd class="info-value">{work.premiered}</dd>
            </div>
          {/if}
          {#if work.rating}
            <div class="info-item">
              <dt class="info-label">{$t('rating')}</dt>
              <dd class="info-value">{work.rating.toFixed(1)} / 10</dd>
            </div>
          {/if}
          {#if work.mpaa}
            <div class="info-item">
              <dt class="info-label">{$t('classification')}</dt>
              <dd class="info-value">{work.mpaa}</dd>
            </div>
          {/if}
          <div class="info-item full">
            <dt class="info-label">{$t('work_identifier')}</dt>
            <dd class="info-value path-row">
              <code class="path">{work.id}</code>
              <button type="button" class="copy-btn" aria-label={$t('copy_the_work_identifier')} onclick={() => copyText('work', work.id)}>
                <Icon name={copiedKey === 'work' ? 'check' : 'copy'} size={14} />
                <span>{copiedKey === 'work' ? 'Copié' : 'Copier'}</span>
              </button>
            </dd>
          </div>
          {#if work.globalMediaId}
            <div class="info-item full">
              <dt class="info-label">{$t('global_identity')}</dt>
              <dd class="info-value"><code class="path">{work.globalMediaId}</code></dd>
            </div>
          {/if}
        </dl>
      </section>
    </div>

    <div class="modal-footer">
      <button type="button" class="btn primary-btn" onclick={closeInfo}>{$t('close')}</button>
    </div>
  </div>
</div>

<style>
  /* Modals */
  .modal-overlay {
    position: fixed;
    inset: 0;
    z-index: 2000;
    display: grid;
    place-items: center;
    padding: 24px;
  }

  .modal-backdrop-click {
    position: absolute;
    inset: 0;
    background: rgb(6 8 14 / 0.55);
    backdrop-filter: blur(4px);
    border: none;
    cursor: default;
  }

  .modal-card {
    position: relative;
    z-index: 1;
    width: 100%;
    max-width: 600px;
    max-height: calc(100dvh - 48px);
    overflow-y: auto;
    overscroll-behavior: contain;
    background: var(--bg-3);
    border: 1px solid var(--line);
    border-radius: var(--r-xl);
    box-shadow: var(--shadow);
    color: var(--tx);
    display: flex;
    flex-direction: column;
  }

  .modal-card.wide {
    max-width: 800px;
  }

  .modal-card.info-card { max-width: 860px; }

  .modal-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 24px 28px 4px;
  }

  .modal-title-group {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    color: var(--mu);
  }

  .modal-title-group h3 {
    margin: 0;
    font-size: 24px;
    font-weight: 800;
    letter-spacing: -0.02em;
    color: var(--tx);
  }

  .close-modal-btn {
    display: grid;
    place-items: center;
    flex: none;
    width: 44px;
    height: 44px;
    padding: 0;
    border: none;
    border-radius: var(--r-md);
    background: var(--pn);
    color: var(--tx);
    cursor: pointer;
    transition: background-color var(--t-fast) var(--ease);
  }

  .close-modal-btn:hover {
    background: var(--pn-2);
  }

  .modal-body {
    padding: 20px 28px;
    display: flex;
    flex-direction: column;
    gap: 24px;
  }

  .modal-footer {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 10px;
    padding: 8px 28px 24px;
  }

  .info-note {
    margin: 0;
    color: var(--mu);
    font-size: 14px;
    line-height: 1.5;
  }

  .version-card {
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
    background: var(--pn);
    overflow: hidden;
  }

  .version-card > summary {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 12px;
    min-height: 52px;
    padding: 12px 16px;
    cursor: pointer;
    list-style: none;
  }

  .version-card > summary::-webkit-details-marker {
    display: none;
  }

  .version-card > summary::before {
    content: '';
    flex: none;
    width: 8px;
    height: 8px;
    border-right: 2px solid var(--mu);
    border-bottom: 2px solid var(--mu);
    transform: rotate(-45deg);
    transition: transform var(--t-fast) var(--ease);
  }

  .version-card[open] > summary::before {
    transform: rotate(45deg);
  }

  .version-card > summary:focus-visible {
    outline: 2px solid var(--ac);
    outline-offset: -2px;
  }

  .version-title {
    font-size: 15px;
    font-weight: 750;
    color: var(--tx);
    overflow-wrap: anywhere;
  }

  .version-node {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-left: auto;
    font-size: 13px;
    font-weight: 600;
    color: var(--mu);
  }

  .status-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--err);
  }

  .status-dot.online { background: var(--ok); }

  .status-dot.revoked { background: var(--warn); }

  .version-body {
    display: flex;
    flex-direction: column;
    gap: 22px;
    padding: 6px 16px 18px;
    border-top: 1px solid var(--line);
    background: var(--bg-3);
  }

  .version-actions {
    display: flex;
    justify-content: flex-end;
    padding-top: 8px;
  }

  .version-card > .info-note,
  .info-error-row {
    padding: 4px 16px 16px;
  }

  .info-error-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    color: var(--err);
    font-size: 14px;
  }

  .info-section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .info-section h4 {
    margin: 0;
    padding: 12px 0 8px;
    font-size: 12px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.07em;
    color: var(--mu);
    border-bottom: 1px solid var(--line);
  }

  .info-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 14px 20px;
    margin: 0;
  }

  .info-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    font-size: 14px;
  }

  .info-item.full {
    grid-column: 1 / -1;
  }

  .info-label {
    font-size: 13px;
    color: var(--mu);
  }

  .info-value {
    margin: 0;
    color: var(--tx);
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .info-value.muted,
  .track-row.muted {
    color: var(--mu);
    font-weight: 500;
  }

  .info-error {
    color: var(--err);
  }

  .info-sub {
    display: block;
    margin-top: 2px;
    color: var(--mu);
    font-size: 12.5px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .info-value code,
  .info-sub code,
  code.path {
    font-family: var(--font-mono);
    font-size: 12.5px;
    font-weight: 500;
  }

  .path-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
  }

  code.path {
    flex: 1 1 auto;
    min-width: 0;
    padding: 8px 10px;
    border-radius: var(--r-sm);
    background: var(--pn);
    color: var(--tx);
    line-height: 1.45;
    overflow-wrap: anywhere;
    word-break: break-all;
    user-select: all;
  }

  code.path.small {
    display: block;
    margin-top: 8px;
    font-size: 12px;
  }

  .copy-btn {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 6px;
    min-height: 36px;
    padding: 0 12px;
    font-size: 13px;
    font-weight: 700;
    border-radius: var(--r-sm);
    background: var(--pn);
    border: 1px solid transparent;
    color: var(--tx);
    cursor: pointer;
    transition: background-color var(--t-fast) var(--ease);
  }

  .copy-btn:hover {
    background: var(--pn-2);
  }

  .copy-btn:focus-visible {
    outline: 2px solid var(--ac);
    outline-offset: 2px;
  }

  .tag-status {
    display: inline-block;
    padding: 2px 8px;
    border-radius: var(--r-pill);
    font-size: 12px;
    font-weight: 700;
    margin-left: 6px;
  }

  .tag-status.online {
    background: var(--ok-soft);
    color: var(--ok);
  }

  .tag-status.offline {
    background: var(--err-soft);
    color: var(--err);
  }

  .tag-status.revoked {
    background: var(--warn-soft);
    color: var(--warn);
  }

  .version-card > summary .tag-status {
    margin-left: 0;
  }

  .track-list {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .track-row {
    padding: 10px 12px;
    border-radius: var(--r-md);
    background: var(--pn);
    font-size: 14px;
    min-width: 0;
  }

  .track-head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 10px;
    color: var(--tx);
    overflow-wrap: anywhere;
  }

  .track-index {
    padding: 1px 7px;
    border-radius: var(--r-pill);
    background: var(--pn-2);
    color: var(--mu);
    font-size: 11.5px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }

  .track-title {
    color: var(--mu);
    font-weight: 500;
  }

  .track-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 8px;
  }

  .track-chip {
    padding: 4px 10px;
    border-radius: var(--r-pill);
    background: var(--bg-3);
    border: 1px solid var(--line);
    color: var(--tx);
    font-size: 12.5px;
    font-weight: 600;
  }

  .track-chip.role {
    background: var(--ac-soft);
    border-color: transparent;
    color: var(--ac);
  }

  /* Buttons */
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 44px;
    padding: 0 18px;
    border-radius: var(--r-md);
    font-size: 14px;
    font-weight: 700;
    cursor: pointer;
    border: 1px solid transparent;
    transition: background-color var(--t-fast) var(--ease), color var(--t-fast) var(--ease), opacity var(--t-fast) var(--ease), transform var(--t-fast) var(--ease);
  }

  .btn:active:not(:disabled) {
    transform: scale(0.98);
  }

  .primary-btn {
    background: var(--btn);
    color: var(--btn-tx);
  }

  .primary-btn:hover:not(:disabled) {
    opacity: 0.9;
  }

  .outline-btn {
    background: transparent;
    border-color: var(--line-2);
    color: var(--tx);
  }

  .outline-btn:hover:not(:disabled) {
    background: var(--pn);
  }

  .btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .btn.small {
    min-height: 36px;
    padding: 0 12px;
    font-size: 13px;
  }

  .status-msg.error { color: var(--err); }

  @media (max-width: 639px) {
  .modal-overlay {
        padding: 0;
        place-items: stretch;
      }
  .modal-card,
      .modal-card.wide {
        max-width: none;
        max-height: 100dvh;
        height: 100dvh;
        border: 0;
        border-radius: 0;
      }
  .modal-header { padding: 20px 16px 4px; }
  .modal-body { padding: 16px; }
  .modal-footer { padding: 8px 16px calc(20px + env(safe-area-inset-bottom, 0px)); }
  .info-grid { grid-template-columns: minmax(0, 1fr); }
  .info-item.full { grid-column: auto; }
  .path-row { flex-wrap: wrap; }
  .path-row code.path { flex-basis: 100%; }
  .version-node { margin-left: 0; flex-basis: 100%; }
  .version-body { padding: 4px 12px 14px; }
}
</style>
