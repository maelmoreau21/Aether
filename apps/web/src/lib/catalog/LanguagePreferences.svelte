<script lang="ts">
  import { onMount } from 'svelte';
  import { fmt, locale, localeOptions, setLocale, t, type SupportedLocale } from '../i18n';
  import { ensurePreferences, preferenceState, savePreferences, type PreferencePatch } from '../preferences';
  import { METADATA_LANGUAGES, MAX_FALLBACK_LANGUAGES, cleanFallbacks } from '../i18n/languages';
  import SettingGroup from '../ui/SettingGroup.svelte';
  import SettingRow from '../ui/SettingRow.svelte';
  import Icon from '../ui/Icon.svelte';

  // Five independent choices. Each one is saved on its own; a missing value means "follow the
  // setting shown in its description", never a hidden copy of another language.
  const prefs = $derived($preferenceState);
  let status = $state<'' | 'saved' | 'failed'>('');
  let pendingFallback = $state('');

  onMount(() => { void ensurePreferences().catch(() => {}); });

  async function save(patch: PreferencePatch) {
    status = '';
    status = (await savePreferences(patch)) ? 'saved' : 'failed';
  }
  const valueOf = (event: Event) => (event.currentTarget as HTMLSelectElement).value;
  const optional = (value: string) => (value === '' ? null : value);

  const fallbacks = $derived(prefs.metadataFallbackLocales ?? []);
  const metadataLanguage = $derived(prefs.metadataLocale ?? '');
  const audioChoices = $derived(['original', ...METADATA_LANGUAGES.map(language => language.split('-')[0]).filter((code, index, all) => all.indexOf(code) === index)]);

  function addFallback() {
    if (!pendingFallback) return;
    const next = cleanFallbacks([...fallbacks, pendingFallback], metadataLanguage || $locale);
    pendingFallback = '';
    void save({ metadataFallbackLocales: next.length ? next : null });
  }
  function removeFallback(code: string) {
    const next = fallbacks.filter(language => language !== code);
    void save({ metadataFallbackLocales: next.length ? next : null });
  }
  const choosable = $derived(METADATA_LANGUAGES.filter(code => !fallbacks.includes(code) && code !== (metadataLanguage || $locale)));
</script>

<h2 class="page-title">{$t('lang_page_title')}</h2>
<p class="intro">{$t('lang_page_intro')}</p>

<SettingGroup title={$t('lang_interface_title')}>
  <SettingRow label={$t('language')} hint={$t('lang_interface_note')}>
    {#snippet children(id)}
      <select {id} value={$locale} onchange={(event) => setLocale(valueOf(event) as SupportedLocale)}>
        {#each localeOptions as option (option.code)}<option value={option.code}>{$fmt.language(option.code)}</option>{/each}
      </select>
    {/snippet}
  </SettingRow>
</SettingGroup>

<SettingGroup title={$t('lang_metadata_title')}>
  <SettingRow label={$t('lang_metadata_label')} hint={$t('lang_metadata_note')}>
    {#snippet children(id)}
      <select {id} value={metadataLanguage} onchange={(event) => void save({ metadataLocale: optional(valueOf(event)) })}>
        <option value="">{$t('lang_follow_interface')}</option>
        {#each METADATA_LANGUAGES as code (code)}<option value={code}>{$fmt.language(code)}</option>{/each}
      </select>
    {/snippet}
  </SettingRow>
  <SettingRow label={$t('lang_fallbacks')} hint={$t('lang_availability_note')} stacked>
    {#snippet children(id)}
      <div class="fallbacks">
        {#each fallbacks as code, index (code)}
          <span class="chip"><span>{index + 1}. {$fmt.language(code)}</span><button type="button" onclick={() => removeFallback(code)} aria-label={$t('lang_fallback_remove', { language: $fmt.language(code) })}><Icon name="close" size={14} /></button></span>
        {/each}
        {#if fallbacks.length < MAX_FALLBACK_LANGUAGES}
          <select {id} aria-label={$t('lang_fallback_add')} bind:value={pendingFallback} onchange={addFallback}>
            <option value="">{$t('lang_fallback_add')}</option>
            {#each choosable as code (code)}<option value={code}>{$fmt.language(code)}</option>{/each}
          </select>
        {:else}<span class="limit">{$t('lang_fallbacks_limit')}</span>{/if}
      </div>
    {/snippet}
  </SettingRow>
</SettingGroup>

<SettingGroup title={$t('lang_artwork_title')}>
  <SettingRow label={$t('lang_artwork_label')} hint={$t('lang_artwork_note')}>
    {#snippet children(id)}
      <select {id} value={prefs.artworkLocale ?? ''} onchange={(event) => void save({ artworkLocale: optional(valueOf(event)) })}>
        <option value="">{$t('lang_follow_metadata')}</option>
        {#each METADATA_LANGUAGES as code (code)}<option value={code}>{$fmt.language(code)}</option>{/each}
      </select>
    {/snippet}
  </SettingRow>
</SettingGroup>

<SettingGroup title={$t('lang_audio_and_subtitles')}>
  <SettingRow label={$t('settings_pref_audio')} hint={$t('lang_audio_note')}>
    {#snippet children(id)}
      <select {id} value={prefs.audioLanguage ?? ''} onchange={(event) => void save({ audioLanguage: optional(valueOf(event)) })}>
        <option value="">{$t('lang_follow_interface')}</option>
        {#each audioChoices as code (code)}<option value={code}>{code === 'original' ? $t('original_version') : $fmt.language(code)}</option>{/each}
      </select>
    {/snippet}
  </SettingRow>
  <SettingRow label={$t('lang_subtitles_label')} hint={$t('lang_subtitles_note')}>
    {#snippet children(id)}
      <select {id} value={prefs.subtitleLanguage ?? ''} onchange={(event) => void save({ subtitleLanguage: optional(valueOf(event)) })}>
        <option value="">{$t('lang_follow_metadata')}</option>
        {#each audioChoices.filter(code => code !== 'original') as code (code)}<option value={code}>{$fmt.language(code)}</option>{/each}
      </select>
    {/snippet}
  </SettingRow>
</SettingGroup>

<p class="status" role="status" aria-live="polite">
  {#if status === 'saved'}{$t('lang_saved')}{:else if status === 'failed'}{$t('save_preferences_failed')}{/if}
</p>

<style>
  .page-title { margin: 0; padding: 0 4px; font-size: 24px; font-weight: 800; letter-spacing: -0.02em; }
  .intro { margin: 6px 0 28px; padding: 0 4px; max-width: 70ch; color: var(--mu); font-size: 14px; line-height: 1.5; }
  .fallbacks { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; width: 100%; }
  .chip { display: inline-flex; align-items: center; gap: 6px; height: 42px; padding: 0 6px 0 14px; border-radius: var(--r-sm); background: var(--pn-2); font-size: 14px; font-weight: 600; }
  .chip button { display: grid; place-items: center; width: 30px; height: 30px; min-height: 30px; padding: 0; border: 0; border-radius: var(--radius-sm); background: none; color: var(--mu); }
  .chip button:hover { background: var(--pn-2); color: var(--tx); }
  .limit { color: var(--mu); font-size: 13px; }
  .status { min-height: 1.25em; margin: -12px 0 0; padding: 0 4px; color: var(--ok); font-size: 14px; font-weight: 600; }
</style>
