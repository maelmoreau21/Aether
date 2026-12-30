<script lang="ts">
  import { onMount } from 'svelte';
  import { preferences, ensurePreferences, savePreferences } from '../preferences';
  import { resolve } from '$app/paths';
  import { goto } from '$app/navigation';
  import { session, onSessionGenerationChange } from '../auth/session';
  import { features } from '../applications/api';
  import ProfileAvatar from '../ui/ProfileAvatar.svelte';
  import AppearanceCustomization from './AppearanceCustomization.svelte';
  import RecommendationSettings from './RecommendationSettings.svelte';
  import NotificationSettings from './NotificationSettings.svelte';
  import SyncSettings from './SyncSettings.svelte';
  import AvatarEditor from './AvatarEditor.svelte';
  import OidcSettings from '../auth/OidcSettings.svelte';
  import AccountSecurity from '../auth/AccountSecurity.svelte';
  import LanguagePreferences from './LanguagePreferences.svelte';
  import SettingGroup from '../ui/SettingGroup.svelte';
  import SettingRow from '../ui/SettingRow.svelte';
  import Icon from '../ui/Icon.svelte';
  import type { IconName } from '../ui/Icon.svelte';
  import { t, locale, localeOptions, setLocale, type TranslationKey, type SupportedLocale } from '../i18n';
  import { themeMode, setTheme, getTvMode, setTvMode, type ThemeMode, type TvMode } from '../theme';
  import { DEFAULT_SUBTITLE_STYLE, sanitizeSubtitleStyle, subtitleStyleToCss, type SubtitleStyle } from '../player/subtitle-style';
  import { fetchServerConfig, type AppServerConfig } from '../config/brand';
  import { defaultArtworkRotationPolicy, setArtworkRotationPolicy, type ArtworkRotationPolicy } from './artwork-rotation-policy.svelte';
  import { playbackPreferences, trackPreferences, SKIP_SECONDS, segmentBehavior, segmentBehaviorPatch, segmentBehaviors, skippableKinds, type SegmentBehavior, type SkippableKind } from '../player/playback-preferences';
  import { invalidateLatestCatalog } from './page-cache';
  import { isSafeHttpUrl } from '../safe-url';

  let serverConfig = $state<AppServerConfig | null>(null);
  let statisticsVisible = $state(false);
  onMount(() => {
    let revision=0,disposed=false;
    const refresh=async()=>{const request=++revision;if(!$session){statisticsVisible=false;return;}try{const response=await fetch('/api/v1/playback/statistics',{credentials:'same-origin',cache:'no-store',signal:AbortSignal.timeout(5000)});if(!response.ok)return;const value=await response.json();if(!disposed&&request===revision){statisticsVisible=value.canView===true;if(!statisticsVisible&&current==='statistics')current='account';}}catch{/* Optional feature stays hidden. */}};
    void refresh();const off=onSessionGenerationChange(()=>{statisticsVisible=false;void refresh();});
    window.addEventListener('statistics-settings-changed',refresh);
    const timer=setInterval(()=>{if(document.visibilityState!=='visible')return;void refresh();},60000);
    return()=>{disposed=true;revision++;off();clearInterval(timer);window.removeEventListener('statistics-settings-changed',refresh);};
  });


  let {
    prefAudio = $bindable('fr'),
    prefSubtitles = $bindable('foreign'),
    onSavePreference
  }: {
    prefAudio: string;
    prefSubtitles: string;
    onSavePreference: (key: string, value: string) => void;
  } = $props();

  const displayName = $derived($session?.user.displayName || $session?.user.login || 'Utilisateur');
  const hasDistinctName = $derived(
    Boolean($session?.user.displayName && $session?.user.displayName !== $session?.user.login)
  );

  let current = $state('account');
  let audioOffset = $state(preferences().offsets?.audio ?? 0);
  let subtitleOffset = $state(preferences().offsets?.subtitle ?? 0);
  // Per kind of segment: skip by itself, show the button, or do nothing.
  const readBehaviors = (saved: ReturnType<typeof preferences>) =>
    Object.fromEntries(skippableKinds.map(kind => [kind, segmentBehavior(saved, kind)])) as Record<SkippableKind, SegmentBehavior>;
  let segmentChoices = $state(readBehaviors(preferences()));
  let trickplayPreviews = $state(preferences().trickplayPreviews !== false);
  let offsetsEdited = false;
  let playbackDefaults = $state(playbackPreferences(preferences()));
  let playbackEdited = false;
  let rememberAudioSelections = $state(trackPreferences(preferences()).rememberAudioSelections);
  let rememberSubtitleSelections = $state(trackPreferences(preferences()).rememberSubtitleSelections);
  let playDefaultAudioTrack = $state(trackPreferences(preferences()).playDefaultAudioTrack);
  let selectionEdited = false;
  let hidePlayedInLatest = $state(preferences().hidePlayedInLatest === true);
  let autoPlaylists = $state(preferences().autoPlaylists !== false);
  let autoPlaylistsEdited = false;
  // Streaming: quality, remote ceiling, HDR, channels, night mode, accessibility tracks.
  const readStreaming = (saved: ReturnType<typeof preferences>) => ({
    streamingQuality: saved.streamingQuality ?? 'auto',
    maxBitrateKbps: saved.maxBitrateKbps ?? 0,
    hdrToneMapping: saved.hdrToneMapping ?? 'auto',
    audioChannels: saved.audioChannels ?? 'stereo',
    audioEnhancement: saved.audioEnhancement ?? 'off',
    preferAudioDescription: saved.preferAudioDescription === true,
    preferSdhSubtitles: saved.preferSdhSubtitles === true
  });
  let streaming = $state(readStreaming(preferences()));
  let streamingEdited = false;
  function saveStreaming() {
    streamingEdited = true;
    void savePreferences({ ...streaming, maxBitrateKbps: Number(streaming.maxBitrateKbps) });
  }
  const STREAMING_QUALITIES = ['auto', 'original', '2160', '1440', '1080', '720', '480', '360'] as const;
  const STREAMING_BITRATES = [0, 40000, 20000, 10000, 8000, 4000, 2000, 1000] as const;
  let latestEdited = false;
  function saveTrackDefaults() {
    selectionEdited = true;
    void savePreferences({ rememberAudioSelections, rememberSubtitleSelections, playDefaultAudioTrack });
  }
  async function saveLatestPreference() {
    latestEdited = true;
    if (await savePreferences({ hidePlayedInLatest })) invalidateLatestCatalog();
  }
  function saveAutoPlaylists() {
    autoPlaylistsEdited = true;
    void savePreferences({ autoPlaylists });
  }
  function savePlaybackDefaults() {
    playbackEdited = true;
    savePreferences({ ...playbackDefaults });
  }
  let artworkRotation = $state<ArtworkRotationPolicy>({ ...defaultArtworkRotationPolicy, ...preferences().artworkRotation });
  let artworkEdited = false;
  let artworkError = $state('');

  let subtitleStyle = $state<Required<SubtitleStyle>>({
    ...DEFAULT_SUBTITLE_STYLE,
    ...sanitizeSubtitleStyle(preferences().subtitleStyle)
  });
  const previewSubtitleCss = $derived(subtitleStyleToCss(subtitleStyle));

  function updateSubtitleStyle<K extends keyof Required<SubtitleStyle>>(key: K, value: Required<SubtitleStyle>[K]) {
    subtitleStyle = { ...subtitleStyle, [key]: value };
    savePreferences({ subtitleStyle: { ...subtitleStyle } });
  }
  // `feature`: entry listed only while that optional extension is active. The
  // panel itself still opens from its hash so a link never lands on the wrong page.
  const pages: readonly { id: string; labelKey: TranslationKey; icon: IconName; groupKey: TranslationKey; feature?: 'requests' | 'reports' }[] = [
    { id: 'account', labelKey: 'settings_nav_profile', icon: 'profile', groupKey: 'settings_group_me' },
    { id: 'requests', labelKey: 'settings_requests', icon: 'sparkles', groupKey: 'settings_group_me', feature: 'requests' },
    { id: 'reports', labelKey: 'settings_reports', icon: 'warning', groupKey: 'settings_group_me', feature: 'reports' },
    { id: 'sync', labelKey: 'settings_nav_sync', icon: 'swap', groupKey: 'settings_group_me' },
    { id: 'statistics', labelKey: 'settings_statistics', icon: 'clock', groupKey: 'settings_group_me' },
    { id: 'playback', labelKey: 'settings_nav_playback', icon: 'play', groupKey: 'settings_group_experience' },
    { id: 'display', labelKey: 'settings_nav_display', icon: 'image', groupKey: 'settings_group_experience' },
    { id: 'languages', labelKey: 'lang_nav', icon: 'globe', groupKey: 'settings_group_experience' },
    { id: 'notifications', labelKey: 'settings_nav_notifications', icon: 'bell', groupKey: 'settings_group_experience' },
    { id: 'security', labelKey: 'settings_nav_security', icon: 'shield', groupKey: 'settings_group_security' },
    { id: 'devices', labelKey: 'settings_nav_devices', icon: 'monitor', groupKey: 'settings_group_security' },
    { id: 'about', labelKey: 'settings_nav_about', icon: 'info', groupKey: 'settings_group_server' }
  ] as const;
  // On a phone the sections are a strip that scrolls: the open one must be in sight.
  let sections = $state<HTMLElement>();
  $effect(() => {
    void current;
    const link = sections?.querySelector<HTMLElement>('[aria-current="page"]');
    if (sections && link && sections.scrollWidth > sections.clientWidth) sections.scrollLeft = link.offsetLeft - sections.offsetLeft - (sections.clientWidth - link.offsetWidth) / 2;
  });
  const pageGroups: readonly TranslationKey[] = ['settings_group_me', 'settings_group_experience', 'settings_group_security', 'settings_group_server'];
  let tvMode = $state<TvMode>('auto');
  onMount(() => {
    tvMode = getTvMode();
    let disposed = false;
    void fetchServerConfig().then(cfg => { if (!disposed) serverConfig = cfg; }).catch(() => {});
    void ensurePreferences().then(saved => {
      if (disposed || !saved) return;
      if (!playbackEdited) playbackDefaults = playbackPreferences(saved);
      if (!selectionEdited) {
        const policy = trackPreferences(saved);
        rememberAudioSelections = policy.rememberAudioSelections;
        rememberSubtitleSelections = policy.rememberSubtitleSelections;
        playDefaultAudioTrack = policy.playDefaultAudioTrack;
      }
      if (!latestEdited) hidePlayedInLatest = saved.hidePlayedInLatest === true;
      if (!autoPlaylistsEdited) autoPlaylists = saved.autoPlaylists !== false;
      if (!streamingEdited) streaming = readStreaming(saved);
      if (!offsetsEdited) {
        audioOffset = saved.offsets?.audio ?? 0;
        subtitleOffset = saved.offsets?.subtitle ?? 0;
      }
      if (saved.subtitleStyle) {
        subtitleStyle = { ...DEFAULT_SUBTITLE_STYLE, ...sanitizeSubtitleStyle(saved.subtitleStyle) };
      }
      segmentChoices = readBehaviors(saved);
      trickplayPreviews = saved.trickplayPreviews !== false;
      if (!artworkEdited) artworkRotation = { ...defaultArtworkRotationPolicy, ...saved.artworkRotation };
    }).catch(() => {});
    const sync = () => {
      const hash = window.location.hash.slice(1);
      // The embedded requests panel links administrators to the acquisition screen.
      if (hash === 'acquisition-section') { void goto(resolve('admin/libraries/#acquisition-section'), { replaceState: true }); return; }
      const id = hash === 'appearance' ? 'account' : hash === 'sso' ? 'security' : hash; current = pages.some(page => page.id === id) ? id : 'account';
    };
    sync(); window.addEventListener('hashchange', sync);
    return () => { disposed = true; window.removeEventListener('hashchange', sync); };
  });
  function saveOffsets() {
    offsetsEdited = true;
    if ([audioOffset, subtitleOffset].every(value => Number.isFinite(value) && Math.abs(value) <= 30)) {
      void savePreferences({ offsets: { audio: audioOffset, subtitle: subtitleOffset } });
    }
  }
  async function saveArtworkRotation() {
    artworkEdited = true; artworkError = '';
    const value = { ...artworkRotation };
    try {
      if (await savePreferences({ artworkRotation: value })) setArtworkRotationPolicy(value);
      else artworkError = $t('save_preferences_failed');
    } catch { artworkError = $t('save_preferences_failed'); }
  }
</script>

<div class="settings-view">
  <h1>{$t('settings_title')}</h1>
  <div class="settings-layout">
    <nav class="settings-nav" bind:this={sections} aria-label={$t('settings_title')}>
      {#each pageGroups as group (group)}
        <p class="nav-group">{$t(group)}</p>
        {#each pages.filter(page => page.groupKey === group && (page.id !== 'statistics' || statisticsVisible) && (!page.feature || $features[page.feature])) as page (page.id)}
          <a href={resolve(`settings/#${page.id}`)} onclick={() => current = page.id} class:active={current === page.id} aria-current={current === page.id ? 'page' : undefined}><Icon name={page.icon} size={18} />{$t(page.labelKey)}</a>
        {/each}
      {/each}
      {#if $session?.user.role === 'administrator'}<a href={resolve('admin/libraries/#overview')}><Icon name="dashboard" size={18} />{$t('admin_dashboard')}</a>{/if}
    </nav>
    <div class="settings-content">
      <div hidden={current !== 'account'}>
        <section class="card" aria-label={$t('settings_user_account')}>
          <div class="profile-header-row">
            <ProfileAvatar size={88} />
            <div>
              <h2>{displayName}</h2>
              <p class="muted">{hasDistinctName ? `${$session?.user.login} · ` : ''}{$session?.user.role === 'administrator' ? $t('administrator') : $t('user')}</p>
              <AvatarEditor />
            </div>
          </div>
        </section>

        <SettingGroup title={$t('interface_preferences')}>
          <SettingRow label={$t('theme')}>
            {#snippet children(id)}
              <select {id} value={$themeMode} onchange={(e) => setTheme(e.currentTarget.value as ThemeMode)}>
                <option value="system">{$t('theme_system')}</option>
                <option value="dark">{$t('theme_dark')}</option>
                <option value="light">{$t('theme_light')}</option>
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('language')}>
            {#snippet children(id)}
              <select {id} value={$locale} onchange={(e) => setLocale(e.currentTarget.value as SupportedLocale)}>
                {#each localeOptions as option (option.code)}<option value={option.code} lang={option.code}>{option.name}</option>{/each}
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('tv_mode')} hint={$t('tv_mode_note')}>
            {#snippet children(id)}
              <select {id} value={tvMode} onchange={(e) => { tvMode = e.currentTarget.value as TvMode; setTvMode(tvMode); }}>
                <option value="auto">{$t('tv_mode_auto')}</option>
                <option value="on">{$t('tv_mode_on')}</option>
                <option value="off">{$t('tv_mode_off')}</option>
              </select>
            {/snippet}
          </SettingRow>
        </SettingGroup>

        <SettingGroup title={$t('account_information')}>
          <SettingRow label={$t('settings_auth_type')}>
            <span class="value">{$session?.user.sso === true ? $t('sso_account') : $session?.user.sso === false ? $t('auth_local_sub') : $t('not_communicated')}</span>
          </SettingRow>
          <SettingRow label={$t('settings_unique_id')}>
            <code class="value">{$session?.user.id ?? $t('unknown_value')}</code>
          </SettingRow>
        </SettingGroup>
      </div>
      {#if current === 'display'}<div>
        <AppearanceCustomization />
        <RecommendationSettings />
        <SettingGroup title={$t('home_preferences')}>
          <SettingRow label={$t('hide_watched_new')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={hidePlayedInLatest} onchange={() => void saveLatestPreference()} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('auto_playlists_label')} hint={$t('auto_playlists_note')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={autoPlaylists} onchange={saveAutoPlaylists} />{/snippet}
          </SettingRow>
        </SettingGroup>
        <SettingGroup title={$t('artwork_rotation')} note={$t('artwork_rotation_note')}>
          <SettingRow label={$t('enable_artwork_rotation')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={artworkRotation.enabled} onchange={saveArtworkRotation} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('artwork_language')} hint={$t('artwork_fallback_note')}>
            {#snippet children(id)}
              <select {id} bind:value={artworkRotation.languageMode} onchange={saveArtworkRotation}>
                <option value="interface">{$t('artwork_priority_interface')}</option>
                <option value="original">{$t('artwork_priority_original')}</option>
              </select>
            {/snippet}
          </SettingRow>
        </SettingGroup>
        {#if artworkError}<p class="failed" role="alert">{artworkError}</p>{/if}
      </div>{/if}
      {#if current === 'languages'}<div><LanguagePreferences /></div>{/if}
      <!-- Data panels mount only while shown: nothing is fetched for hidden pages. -->
      {#if current === 'requests'}
        <div class="embedded-panel">
          <h2>{$t('settings_requests')}</h2>
          {#await import('../applications/Requests.svelte') then { default: Requests }}
            <Requests embedded />
          {/await}
        </div>
      {/if}
      {#if current === 'reports'}
        <div class="embedded-panel">
          <h2>{$t('settings_reports')}</h2>
          {#await import('../applications/Reports.svelte') then { default: Reports }}
            <Reports embedded />
          {/await}
        </div>
      {/if}
      {#if current === 'statistics' && statisticsVisible}
        <div class="embedded-panel">
          {#await import('../statistics/Statistics.svelte') then { default: Statistics }}
            <Statistics embedded />
          {/await}
        </div>
      {/if}
      {#if current === 'security'}<div><AccountSecurity mode="security" /><SettingGroup title={$t('sso_connection')}><div class="padded"><OidcSettings embedded /></div></SettingGroup></div>{/if}
      {#if current === 'notifications'}<div><NotificationSettings /></div>{/if}
      {#if current === 'devices'}<div><section class="card"><h2>{$t('settings_nav_devices')}</h2><AccountSecurity mode="devices" /></section></div>{/if}
      {#if current === 'playback'}<div>
        <SettingGroup title={$t('playback_controls')}>
          <SettingRow label={$t('autoplay_next')} hint={$t('autoplay_note')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={playbackDefaults.autoplayNextEpisode} onchange={savePlaybackDefaults} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('ask_still_watching')} hint={$t('ask_still_watching_note')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={playbackDefaults.askStillWatching} disabled={!playbackDefaults.autoplayNextEpisode} onchange={savePlaybackDefaults} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('back_by')}>
            {#snippet children(id)}
              <select {id} bind:value={playbackDefaults.skipBackSeconds} onchange={savePlaybackDefaults}>
                {#each SKIP_SECONDS as seconds (seconds)}<option value={seconds}>{seconds} {$t('seconds')}</option>{/each}
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('forward_by')} hint={$t('player_duration_note')}>
            {#snippet children(id)}
              <select {id} bind:value={playbackDefaults.skipForwardSeconds} onchange={savePlaybackDefaults}>
                {#each SKIP_SECONDS as seconds (seconds)}<option value={seconds}>{seconds} {$t('seconds')}</option>{/each}
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('trickplay_previews_pref')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={trickplayPreviews} onchange={() => savePreferences({ trickplayPreviews })} />{/snippet}
          </SettingRow>
        </SettingGroup>
        <SettingGroup title={$t('intros_credits')} note={$t('segment_behavior_note')}>
          {#each skippableKinds as kind (kind)}
          <SettingRow label={$t(`segment_behavior_${kind}`)}>
            {#snippet children(id)}
              <select {id} bind:value={segmentChoices[kind]} onchange={() => savePreferences(segmentBehaviorPatch(kind, segmentChoices[kind]))}>
                {#each segmentBehaviors as behavior (behavior)}<option value={behavior}>{$t(`segment_behavior_${behavior}`)}</option>{/each}
              </select>
            {/snippet}
          </SettingRow>
          {/each}
        </SettingGroup>
        <SettingGroup title={$t('track_selection')}>
          <SettingRow label={$t('settings_pref_subtitles')}>
            {#snippet children(id)}
              <select {id} bind:value={prefSubtitles} onchange={() => onSavePreference('media_pref_subtitles', prefSubtitles)}>
                <option value="forced">{$t('settings_sub_forced')}</option>
                <option value="foreign">{$t('settings_sub_foreign')}</option>
                <option value="always">{$t('settings_sub_all')}</option>
                <option value="off">{$t('settings_sub_none')}</option>
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('prefer_default_audio')} hint={$t('default_track_note')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={playDefaultAudioTrack} onchange={saveTrackDefaults} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('remember_audio')} hint={$t('manual_choices_note')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={rememberAudioSelections} onchange={saveTrackDefaults} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('remember_subtitles')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={rememberSubtitleSelections} onchange={saveTrackDefaults} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('prefer_audio_description')} hint={$t('accessibility_tracks_note')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={streaming.preferAudioDescription} onchange={saveStreaming} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('prefer_sdh_subtitles')}>
            {#snippet children(id)}<input {id} type="checkbox" bind:checked={streaming.preferSdhSubtitles} onchange={saveStreaming} />{/snippet}
          </SettingRow>
        </SettingGroup>
        <SettingGroup title={$t('streaming_quality')} note={$t('streaming_quality_note')}>
          <SettingRow label={$t('quality')}>
            {#snippet children(id)}
              <select {id} bind:value={streaming.streamingQuality} onchange={saveStreaming}>
                {#each STREAMING_QUALITIES as value (value)}<option {value}>{value === 'auto' ? $t('quality_auto') : value === 'original' ? $t('quality_original') : `${value}p`}</option>{/each}
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('max_bitrate')}>
            {#snippet children(id)}
              <select {id} bind:value={streaming.maxBitrateKbps} onchange={saveStreaming}>
                {#each STREAMING_BITRATES as value (value)}<option {value}>{value === 0 ? $t('bitrate_unlimited') : $t('bitrate_mbps', { value: value / 1000 })}</option>{/each}
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('hdr_tone_mapping')}>
            {#snippet children(id)}
              <select {id} bind:value={streaming.hdrToneMapping} onchange={saveStreaming}>
                <option value="auto">{$t('hdr_tone_mapping_auto')}</option>
                <option value="always">{$t('hdr_tone_mapping_always')}</option>
                <option value="never">{$t('hdr_tone_mapping_never')}</option>
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('audio_channels')}>
            {#snippet children(id)}
              <select {id} bind:value={streaming.audioChannels} onchange={saveStreaming}>
                <option value="stereo">{$t('audio_channels_stereo')}</option>
                <option value="surround">{$t('audio_channels_surround')}</option>
                <option value="passthrough">{$t('audio_channels_passthrough')}</option>
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('audio_enhancement')} hint={$t('audio_enhancement_note')}>
            {#snippet children(id)}
              <select {id} bind:value={streaming.audioEnhancement} onchange={saveStreaming}>
                <option value="off">{$t('none')}</option>
                <option value="normalize">{$t('volume_levelling')}</option>
                <option value="night">{$t('night_mode')}</option>
              </select>
            {/snippet}
          </SettingRow>
        </SettingGroup>
        <SettingGroup title={$t('subtitle_style')} note={$t('subtitle_style_note')}>
          <div class="subtitle-preview-box" aria-hidden="true">
            <span
              class="subtitle-preview-text"
              style:color={previewSubtitleCss.color}
              style:font-size={previewSubtitleCss.fontSize}
              style:font-family={previewSubtitleCss.fontFamily}
              style:background-color={previewSubtitleCss.backgroundColor}
              style:text-shadow={previewSubtitleCss.textShadow}
            >
              {$t('subtitle_example')}
            </span>
          </div>
          <SettingRow label={$t('font_size')}>
            {#snippet children(id)}
              <select {id} value={subtitleStyle.fontSize} onchange={(e) => updateSubtitleStyle('fontSize', e.currentTarget.value as 'small' | 'medium' | 'large' | 'x-large')}>
                <option value="small">{$t('small')}</option>
                <option value="medium">{$t('medium_default')}</option>
                <option value="large">{$t('large')}</option>
                <option value="x-large">{$t('extra_large')}</option>
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('font_family')}>
            {#snippet children(id)}
              <select {id} value={subtitleStyle.fontFamily} onchange={(e) => updateSubtitleStyle('fontFamily', e.currentTarget.value as 'sans-serif' | 'serif' | 'monospace')}>
                <option value="sans-serif">{$t('sans_serif')}</option>
                <option value="serif">{$t('serif')}</option>
                <option value="monospace">{$t('monospace')}</option>
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('text_outline_shadow')}>
            {#snippet children(id)}
              <select {id} value={subtitleStyle.textShadow} onchange={(e) => updateSubtitleStyle('textShadow', e.currentTarget.value as 'none' | 'outline' | 'drop-shadow')}>
                <option value="drop-shadow">{$t('drop_shadow_default')}</option>
                <option value="outline">{$t('strong_black_outline')}</option>
                <option value="none">{$t('no_outline_shadow')}</option>
              </select>
            {/snippet}
          </SettingRow>
          <SettingRow label={$t('text_color')}>
            {#snippet children(id)}<input {id} type="color" value={subtitleStyle.textColor} onchange={(e) => updateSubtitleStyle('textColor', e.currentTarget.value)} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('background_color')}>
            {#snippet children(id)}<input {id} type="color" value={subtitleStyle.backgroundColor} onchange={(e) => updateSubtitleStyle('backgroundColor', e.currentTarget.value)} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('background_opacity', { value: subtitleStyle.backgroundOpacity })}>
            {#snippet children(id)}<input {id} type="range" min="0" max="100" step="5" value={subtitleStyle.backgroundOpacity} oninput={(e) => updateSubtitleStyle('backgroundOpacity', Number(e.currentTarget.value))} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('subtitle_position', { value: subtitleStyle.position })} hint={$t('subtitle_position_note')}>
            {#snippet children(id)}<input {id} type="range" min="0" max="40" step="2" value={subtitleStyle.position} oninput={(e) => updateSubtitleStyle('position', Number(e.currentTarget.value))} />{/snippet}
          </SettingRow>
        </SettingGroup>
        <SettingGroup title={$t('synchronization')} note={$t('offset_note')}>
          <SettingRow label={$t('audio_offset_seconds_label')}>
            {#snippet children(id)}<input {id} type="number" min="-30" max="30" step="0.1" required bind:value={audioOffset} oninput={() => { offsetsEdited = true; }} onchange={saveOffsets} />{/snippet}
          </SettingRow>
          <SettingRow label={$t('subtitle_offset_seconds_label')}>
            {#snippet children(id)}<input {id} type="number" min="-30" max="30" step="0.1" required bind:value={subtitleOffset} oninput={() => { offsetsEdited = true; }} onchange={saveOffsets} />{/snippet}
          </SettingRow>
        </SettingGroup>
      </div>{/if}
      {#if current === 'sync'}<div><SyncSettings /></div>{/if}
      {#if current === 'about'}<div>
        <section class="card" aria-labelledby="about-heading">
          <h2 id="about-heading" class="card-title">{$t('about_server', { name: serverConfig?.name || 'Aether' })}</h2>
          <div class="profile-info-list">
            <div class="info-row">
              <span class="label">{$t('version')}</span>
              <span class="val">
                <strong>{serverConfig?.version || '0.1.0'}</strong>
                {#if serverConfig?.channel}
                  <span class="role-badge" class:admin-badge={serverConfig.channel === 'stable'}>
                    {serverConfig.channel}
                  </span>
                {/if}
              </span>
            </div>
            {#if serverConfig?.commit}
              <div class="info-row">
                <span class="label">{$t('git_commit')}</span>
                <span class="val"><code>{serverConfig.commit}</code></span>
              </div>
            {/if}
            {#if serverConfig?.build_date}
              <div class="info-row">
                <span class="label">{$t('build_date')}</span>
                <span class="val">{serverConfig.build_date}</span>
              </div>
            {/if}
            {#if serverConfig?.release_url && isSafeHttpUrl(serverConfig.release_url)}
              <div class="info-row">
                <span class="label">{$t('release_notes')}</span>
                <span class="val">
                  <!-- eslint-disable-next-line svelte/no-navigation-without-resolve -->
                  <a href={serverConfig.release_url} target="_blank" rel="noopener noreferrer">
                    {$t('view_release_on_github', { version: serverConfig.version })}
                  </a>
                </span>
              </div>
            {/if}
            <div class="info-row">
              <span class="label">{$t('runtime_mode')}</span>
              <span class="val"><code>{serverConfig?.mode || 'standalone'}</code></span>
            </div>
          </div>
        </section>
      </div>{/if}
    </div>
  </div>
</div>
<style>
  .settings-view { padding: 20px 0 48px; }
  h1 { font-size: clamp(32px, 4vw, 44px); font-weight: 800; letter-spacing: -0.03em; line-height: 1.02; margin: 0 0 28px; }
  .settings-layout { display: grid; grid-template-columns: 260px minmax(0, 1fr); gap: 32px; align-items: start; }
  .settings-nav { display: flex; flex-direction: column; gap: 2px; position: sticky; top: 88px; }
  .nav-group { margin: 18px 0 6px; padding: 0 12px; font-size: 12px; font-weight: 700; letter-spacing: 0.07em; text-transform: uppercase; color: var(--mu); }
  .nav-group:first-child { margin-top: 0; }
  .settings-nav a {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 42px;
    padding: 0 12px;
    border-radius: var(--r-sm);
    color: var(--mu);
    font-size: 14px;
    font-weight: 600;
    transition: background-color var(--t-fast) ease, color var(--t-fast) ease;
  }
  .settings-nav a:hover { background: var(--pn); color: var(--tx); }
  .settings-nav a.active { background: var(--pn-2); color: var(--tx); }
  .settings-content { min-width: 0; max-width: 900px; display: flex; flex-direction: column; }
  .settings-content:has(.embedded-panel) { max-width: none; }
  .embedded-panel :global(.application-page) { max-width: none; padding: 0; }
  .embedded-panel > h2 { margin-bottom: 4px; }
  .card {
    min-width: 0;
    overflow-wrap: anywhere;
    padding: 24px;
    background: var(--bg-2);
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
    margin-bottom: 32px;
  }
  h2 { font-size: 24px; font-weight: 800; letter-spacing: -0.02em; margin: 0 0 18px; }
  .padded { padding: 16px 20px 4px; }
  .profile-header-row { display: flex; align-items: center; gap: 24px; }
  .profile-header-row h2 { margin: 0; }
  .profile-header-row .muted { margin: 2px 0 0; }
  .value { color: var(--mu); font-size: 14px; font-weight: 600; overflow-wrap: anywhere; }
  code.value { font-family: var(--font-mono); font-size: 13px; }
  .failed { margin: -16px 0 32px; padding: 12px 14px; border-radius: var(--r-sm); background: var(--err-soft); color: var(--err); font-size: 14px; font-weight: 600; }
  .role-badge { display: inline-flex; align-items: center; height: 24px; margin-top: 8px; padding: 0 9px; font-size: 12px; font-weight: 700; border-radius: var(--r-xs); background: var(--pn-2); }
  .admin-badge { background: var(--ac-soft); color: var(--ac); }
  .profile-info-list { display: grid; }
  .info-row { display: grid; grid-template-columns: 180px minmax(0, 1fr); gap: 16px; padding: 16px 0; border-bottom: 1px solid var(--line); font-size: 14px; }
  .info-row:first-child { padding-top: 0; }
  .info-row:last-child { border-bottom: none; padding-bottom: 0; }
  .label { color: var(--mu); font-weight: 600; }
  .val { font-weight: 600; }
  .val code { overflow-wrap: anywhere; font-family: var(--font-mono); font-size: 13px; }
  .muted { color: var(--mu); font-size: 14px; line-height: 1.6; }
  /* Aperçu des sous-titres : posé sur une image sombre neutre, comme dans le lecteur */
  .subtitle-preview-box {
    padding: 36px 20px;
    background: #11151f;
    border-bottom: 1px solid var(--line);
    display: flex;
    align-items: flex-end;
    justify-content: center;
    text-align: center;
    min-height: 160px;
    overflow: hidden;
  }
  .subtitle-preview-text {
    padding: 4px 10px;
    border-radius: 4px;
    display: inline-block;
    max-width: 90%;
    word-break: break-word;
    transition: all var(--t-fast) ease-out;
  }
  @media (max-width: 1023px) {
    .settings-layout { grid-template-columns: minmax(0, 1fr); gap: 20px; }
    .settings-nav { position: static; flex-direction: row; gap: 6px; overflow-x: auto; scrollbar-width: none; padding-bottom: 4px; }
    .nav-group { display: none; }
    .settings-nav a { flex: none; white-space: nowrap; background: var(--pn); min-height: 40px; }
  }
  @media (max-width: 640px) {
    .card { padding: 16px; border-radius: var(--r-md); }
    .info-row { grid-template-columns: minmax(0, 1fr); gap: 6px; }
    .profile-header-row { flex-direction: column; align-items: flex-start; gap: 16px; }
  }
</style>
