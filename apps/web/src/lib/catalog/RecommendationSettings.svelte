<script lang="ts">
  import { session } from '../auth/session';
  import SettingGroup from '../ui/SettingGroup.svelte';
  import SettingRow from '../ui/SettingRow.svelte';
  import { t } from '../i18n';
  type Options = { enabled: boolean; excludeWatched: boolean; historyDays: number };
  let options = $state<Options>({ enabled: true, excludeWatched: true, historyDays: 180 });
  let loading = $state(true);
  let saving = $state(false);
  let error = $state('');
  $effect(() => {
    const owner = $session?.user.id;
    options = { enabled: true, excludeWatched: true, historyDays: 180 };
    error = ''; loading = true;
    const controller = new AbortController();
    if (!owner) { loading = false; return; }
    void fetch('/api/v1/account/recommendations/preferences', { credentials: 'same-origin', cache: 'no-store', signal: controller.signal })
      .then(async response => { if (!response.ok) throw new Error(); const value = await response.json(); if (!controller.signal.aborted) options = value; })
      .catch(() => { if (!controller.signal.aborted) error = $t('unable_to_load_the_preferences'); })
      .finally(() => { loading = false; });
    return () => controller.abort();
  });
  async function save() {
    if (!Number.isInteger(options.historyDays) || options.historyDays < 1 || options.historyDays > 3650) return;
    saving = true; error = '';
    const owner = $session?.user.id;
    try {
      const response = await fetch('/api/v1/account/recommendations/preferences', {
        method: 'PUT', credentials: 'same-origin', cache: 'no-store',
        headers: { 'content-type': 'application/json', 'x-csrf-token': $session?.csrfToken ?? '' },
        body: JSON.stringify(options), signal: AbortSignal.timeout(10000)
      });
      if (!response.ok) throw new Error();
      const value = await response.json();
      if ($session?.user.id !== owner) return;
      options = value;
      window.dispatchEvent(new Event('media-recommendations-changed'));
    } catch { if ($session?.user.id === owner) error = $t('saving_failed_check_your_session_and'); }
    finally { saving = false; }
  }
</script>
<SettingGroup title={$t('personal_recommendations')} note={$t('computed_locally_from_the_genres_people')}>
  <SettingRow label={$t('enable_recommendations_on_the_home_page')}>
    {#snippet children(id)}<input {id} type="checkbox" bind:checked={options.enabled} disabled={loading || saving} onchange={save} />{/snippet}
  </SettingRow>
  <SettingRow label={$t('exclude_content_already_watched')}>
    {#snippet children(id)}<input {id} type="checkbox" bind:checked={options.excludeWatched} disabled={loading || saving || !options.enabled} onchange={save} />{/snippet}
  </SettingRow>
  <SettingRow label={$t('history_used_days')} hint={$t('this_duration_limits_the_computation_it')}>
    {#snippet children(id)}<input {id} type="number" min="1" max="3650" required bind:value={options.historyDays} disabled={loading || !options.enabled} onchange={save} />{/snippet}
  </SettingRow>
</SettingGroup>
{#if error}<p role="alert">{error}</p>{/if}

<style>
  [role='alert'] { margin: -16px 0 32px; padding: 12px 14px; border-radius: var(--r-sm); background: var(--err-soft); color: var(--err); font-size: 14px; font-weight: 600; }
</style>
