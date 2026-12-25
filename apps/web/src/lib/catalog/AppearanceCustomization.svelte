<script lang="ts">
  import { preferenceState, savePreferences, DEFAULT_HOME_SECTIONS, type HomeSection } from '../preferences';
  import SettingGroup from '../ui/SettingGroup.svelte';
  import SettingRow from '../ui/SettingRow.svelte';
  import Icon from '../ui/Icon.svelte';
  import { t, translatedLabels } from '../i18n';
  const names: Readonly<Record<HomeSection, string>> = translatedLabels({ hero: 'featured', continue: 'resume_watching', tonight: 'for_tonight', films: 'recent_films', series: 'recent_series', rated: 'top_rated' });
  const sections = $derived($preferenceState.homeSections ?? DEFAULT_HOME_SECTIONS);
  const hidden = $derived(DEFAULT_HOME_SECTIONS.filter(section => !sections.includes(section)));
  const customised = $derived(Boolean($preferenceState.cardSize && $preferenceState.cardSize !== 'medium') || $preferenceState.cardDensity === 'compact' || sections.join() !== DEFAULT_HOME_SECTIONS.join());
  let saveError = $state('');
  async function save(patch: Parameters<typeof savePreferences>[0]) {
    saveError = await savePreferences(patch) ? '' : $t('saving_failed_change_the_setting_again');
  }
  function move(index: number, direction: number) {
    const next = [...sections];
    [next[index], next[index + direction]] = [next[index + direction], next[index]];
    void save({ homeSections: next });
  }
  function toggle(section: HomeSection) {
    void save({ homeSections: sections.includes(section) ? sections.filter(item => item !== section) : [...sections, section] });
  }
</script>

<SettingGroup title={$t('posters')}>
  <SettingRow label={$t('poster_size')}>
    {#snippet children(id)}
      <select {id} value={$preferenceState.cardSize ?? 'medium'} onchange={event => void save({ cardSize: event.currentTarget.value as 'small' | 'medium' | 'large' })}>
        <option value="small">{$t('small')}</option><option value="medium">{$t('stats_average')}</option><option value="large">{$t('large')}</option>
      </select>
    {/snippet}
  </SettingRow>
  <SettingRow label={$t('card_spacing')}>
    {#snippet children(id)}
      <select {id} value={$preferenceState.cardDensity ?? 'comfortable'} onchange={event => void save({ cardDensity: event.currentTarget.value as 'comfortable' | 'compact' })}>
        <option value="comfortable">{$t('comfortable')}</option><option value="compact">{$t('compact')}</option>
      </select>
    {/snippet}
  </SettingRow>
</SettingGroup>

<SettingGroup title={$t('home_sections')} note={$t('home_sections_note')}>
  {#each [...sections, ...hidden] as section, index (section)}
    {@const shown = index < sections.length}
    <SettingRow label={names[section]}>
      {#snippet children(id)}
        {#if shown}
          <button type="button" aria-label={$t('move_up', { value: names[section] })} disabled={index === 0} onclick={() => move(index, -1)}><Icon name="chevron-up" size={18} /></button>
          <button type="button" aria-label={$t('move_down', { value: names[section] })} disabled={index === sections.length - 1} onclick={() => move(index, 1)}><Icon name="chevron-down" size={18} /></button>
        {/if}
        <input {id} type="checkbox" checked={shown} onchange={() => toggle(section)} />
      {/snippet}
    </SettingRow>
  {/each}
</SettingGroup>
{#if customised}<button type="button" class="restore" onclick={() => void save({ homeSections: [...DEFAULT_HOME_SECTIONS], cardSize: 'medium', cardDensity: 'comfortable' })}>{$t('restore_default_display')}</button>{/if}
{#if saveError}<p role="alert">{saveError}</p>{/if}

<style>
  button { position: relative; z-index: 1; display: grid; place-items: center; width: 38px; height: 38px; min-height: 38px; padding: 0; border: 0; border-radius: var(--r-sm); background: none; color: var(--mu); }
  button:hover:not(:disabled) { background: var(--pn-2); color: var(--tx); }
  button:disabled { opacity: 0.25; }
  button:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .restore { width: auto; height: 44px; margin: -12px 0 32px; padding: 0 18px; background: var(--pn-2); color: var(--tx); font-size: 14px; font-weight: 700; }
  [role='alert'] { margin: 0 0 24px; padding: 12px 14px; border-radius: var(--r-sm); background: var(--err-soft); color: var(--err); font-weight: 600; }
</style>
