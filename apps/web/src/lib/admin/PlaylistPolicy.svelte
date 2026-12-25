<script lang="ts">
  import { onMount } from 'svelte';
  import { adminRequest } from './request';
  import SettingGroup from '../ui/SettingGroup.svelte';
  import SettingRow from '../ui/SettingRow.svelte';
  import { t } from '../i18n';

  interface Policy { allowPublic: boolean; allowSharing: boolean }
  let policy = $state<Policy>({ allowPublic: false, allowSharing: false });
  let busy = $state(true), error = $state('');

  onMount(() => {
    void adminRequest<Policy>('/api/v1/admin/playlists/policy')
      .then(({ allowPublic, allowSharing }) => { policy = { allowPublic, allowSharing }; busy = false; })
      .catch(cause => (error = cause.message));
  });
  async function save(change: Partial<Policy>) {
    const before = policy;
    policy = { ...policy, ...change };
    busy = true; error = '';
    try { await adminRequest('/api/v1/admin/playlists/policy', { method: 'PUT', body: JSON.stringify(policy) }); }
    catch (cause) { policy = before; error = (cause as Error).message; }
    finally { busy = false; }
  }
</script>

<div class="policy">
  <SettingGroup title={$t('playlist_sharing')} note={$t('playlists_remain_reserved_for_signed_in')}>
    <SettingRow label={$t('allow_sharing_with_people')}>
      {#snippet children(id)}<input {id} type="checkbox" checked={policy.allowSharing} disabled={busy} onchange={event => void save({ allowSharing: event.currentTarget.checked })} />{/snippet}
    </SettingRow>
    <SettingRow label={$t('allow_public_playlists_on_the_server')} hint={$t('disabling_an_option_makes_the_affected')}>
      {#snippet children(id)}<input {id} type="checkbox" checked={policy.allowPublic} disabled={busy} onchange={event => void save({ allowPublic: event.currentTarget.checked })} />{/snippet}
    </SettingRow>
  </SettingGroup>
  {#if error}<p role="alert">{error}</p>{/if}
</div>

<style>
  .policy { margin-top: 12px; }
  p { margin: -16px 0 24px; padding: 12px 14px; border-radius: var(--r-sm); background: var(--err-soft); color: var(--err); font-size: 14px; font-weight: 600; }
</style>
