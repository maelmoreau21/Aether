<script lang="ts">
  import { adminRequest } from './request';
  import { serverPresentation } from '../config/presentation';
  import SettingRow from '../ui/SettingRow.svelte';
  import { t } from '../i18n';

  /** Playback, transcoding and device switches; every one is enforced by the Core. */
  interface PlaybackSettings {
    serverName: string; welcomeMessage: string;
    videoTranscodingEnabled?: boolean; audioTranscodingEnabled?: boolean;
    toneMappingEnabled?: boolean; subtitleBurnInEnabled?: boolean; maxTranscodeKbps?: number;
    remoteControlEnabled?: boolean; downloadsEnabled?: boolean; watchTogetherEnabled?: boolean; clusterEnabled?: boolean;
  }
  let video = $state(false), audio = $state(false), toneMapping = $state(true), burnIn = $state(true);
  let maxMbps = $state(0), remote = $state(true), downloads = $state(true), watchTogether = $state(false);
  let base = $state<Pick<PlaybackSettings, 'serverName' | 'welcomeMessage'>>({ serverName: '', welcomeMessage: '' });
  let loading = $state(true), saving = $state(false), error = $state(''), notice = $state('');

  function apply(data: PlaybackSettings) {
    base = { serverName: data.serverName, welcomeMessage: data.welcomeMessage };
    video = data.videoTranscodingEnabled ?? false;
    audio = data.audioTranscodingEnabled ?? false;
    toneMapping = data.toneMappingEnabled ?? true;
    burnIn = data.subtitleBurnInEnabled ?? true;
    maxMbps = (data.maxTranscodeKbps ?? 0) / 1000;
    remote = data.remoteControlEnabled ?? true;
    downloads = data.downloadsEnabled ?? true;
    watchTogether = data.watchTogetherEnabled ?? false;
  }
  async function load() {
    loading = true; error = ''; notice = '';
    try { apply(await adminRequest<PlaybackSettings>('/api/v1/admin/settings')); }
    catch (cause) { error = cause instanceof Error ? cause.message : $t('operation_failed'); }
    finally { loading = false; }
  }
  $effect(() => { void load(); });

  async function save(event: SubmitEvent) {
    event.preventDefault(); if (saving) return; saving = true; error = ''; notice = '';
    try {
      await adminRequest('/api/v1/admin/settings', {
        method: 'PUT',
        body: JSON.stringify({
          ...base,
          videoTranscodingEnabled: video, audioTranscodingEnabled: audio,
          toneMappingEnabled: toneMapping, subtitleBurnInEnabled: burnIn,
          maxTranscodeKbps: Math.round(Math.max(0, maxMbps) * 1000),
          remoteControlEnabled: remote, downloadsEnabled: downloads, watchTogetherEnabled: watchTogether
        })
      });
      const saved = await adminRequest<PlaybackSettings>('/api/v1/admin/settings');
      apply(saved);
      serverPresentation.set(saved);
      notice = $t('settings_saved');
    } catch (cause) { error = cause instanceof Error ? cause.message : $t('operation_failed'); }
    finally { saving = false; }
  }
</script>

<section id="playback-section" aria-labelledby="playback-heading">
  <h2 id="playback-heading" class="h-sr">{$t('admin_playback')}</h2>
  <p class="lead">{$t('admin_playback_intro')}</p>
  <form onsubmit={save}><fieldset disabled={loading || saving}>
    <h3>{$t('playback_transcoding_heading')}</h3>
    <div class="settings-panel">
      <SettingRow label={$t('enable_video_transcoding')}>{#snippet children(id)}<input {id} type="checkbox" bind:checked={video} />{/snippet}</SettingRow>
      <SettingRow label={$t('enable_audio_transcoding')}>{#snippet children(id)}<input {id} type="checkbox" bind:checked={audio} />{/snippet}</SettingRow>
      <SettingRow label={$t('enable_tone_mapping')}>{#snippet children(id)}<input {id} type="checkbox" bind:checked={toneMapping} disabled={!video} />{/snippet}</SettingRow>
      <SettingRow label={$t('enable_subtitle_burn_in')}>{#snippet children(id)}<input {id} type="checkbox" bind:checked={burnIn} disabled={!video} />{/snippet}</SettingRow>
      <SettingRow label={$t('max_transcode_bitrate')} hint={$t('max_transcode_bitrate_hint')}>{#snippet children(id)}<input {id} type="number" min="0" max="120" step="0.5" required bind:value={maxMbps} disabled={!video} />{/snippet}</SettingRow>
    </div>
    <p class="hint">{$t('enable_fallback_transcoding_note')}</p>

    <h3>{$t('playback_devices_heading')}</h3>
    <div class="settings-panel">
      <SettingRow label={$t('enable_remote_control')}>{#snippet children(id)}<input {id} type="checkbox" bind:checked={remote} />{/snippet}</SettingRow>
      <SettingRow label={$t('enable_downloads')} hint={$t('playback_devices_note')}>{#snippet children(id)}<input {id} type="checkbox" bind:checked={downloads} />{/snippet}</SettingRow>
      <SettingRow label={$t('enable_watch_together')} hint={$t('enable_watch_together_note')}>{#snippet children(id)}<input {id} type="checkbox" bind:checked={watchTogether} />{/snippet}</SettingRow>
    </div>
    <div class="actions"><button type="submit">{saving ? $t('loading') : $t('save')}</button></div>
  </fieldset></form>
  {#if loading}<p role="status">{$t('loading_settings_short')}</p>{/if}
  {#if error}<p role="alert">{error}</p>{/if}
  {#if notice}<p role="status">{notice}</p>{/if}
</section>

<style>
  section { display: grid; gap: 20px; min-width: 0; max-width: 760px; font-family: var(--font-sans); color: var(--color-text); }
  h2 { margin: 0; font-size: 26px; font-weight: 700; letter-spacing: -0.02em; line-height: 1.2; }
  h3 { margin: 8px 0 0; font-size: 16px; font-weight: 650; }
  p { margin: 0; font-size: 13px; line-height: 1.6; color: var(--color-muted); }
  .lead { font-size: 14px; margin-top: -12px; }
  fieldset { display: grid; gap: 12px; min-width: 0; margin: 0; padding: 0; border: 0; }
  .settings-panel { display: grid; border: 1px solid var(--line); border-radius: var(--r-lg); background: var(--bg-2); overflow: hidden; }
  .actions { display: flex; justify-content: flex-end; }
  button { display: inline-flex; align-items: center; justify-content: center; min-height: 40px; padding: 8px 20px; border: 0; border-radius: var(--radius-sm); background: var(--color-play); color: var(--color-on-play); font: inherit; font-size: 14px; font-weight: 600; cursor: pointer; transition: background-color var(--transition-fast); }
  button:hover:not(:disabled) { background: var(--color-play-hover); }
  button:disabled { opacity: 0.55; cursor: default; }
  button:focus-visible { outline: 2px solid var(--color-accent); outline-offset: 2px; }
</style>
