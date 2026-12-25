<script lang="ts">
  import { onMount } from 'svelte';
  import { session } from './session';
  import DeviceSessions from './DeviceSessions.svelte';
  import QuickConnectApprove from './QuickConnectApprove.svelte';
  import TwoFactorSettings from './TwoFactorSettings.svelte';
  import AccountPinSettings from './AccountPinSettings.svelte';
  import SettingGroup from '../ui/SettingGroup.svelte';
  import SettingRow from '../ui/SettingRow.svelte';
  import { t } from '../i18n';
  let { mode = 'security' }: { mode?: 'security' | 'devices' } = $props();
  let canCreate=$state(false),login=$state('');
  let currentPassword = $state('');
  let newPassword = $state('');
  let confirmation = $state('');
  let error = $state('');
  let busy = $state(false);
  let editing = $state(false);
  onMount(() => { if (mode !== 'security') return; void fetch('/api/v1/account/local-credentials',{cache:'no-store'}).then(r=>r.ok?r.json():{canCreate:false}).then(v=>canCreate=v.canCreate).catch(()=>{}); });
  async function mutate(path: string, method: string, body?: unknown) {
    error = ''; busy = true;
    try {
      const response = await fetch(path, { method, headers: { 'content-type': 'application/json', 'x-csrf-token': $session?.csrfToken ?? '' }, body: body === undefined ? undefined : JSON.stringify(body) });
      if (!response.ok) {
        const code = (await response.json()).error;
        throw new Error(({ invalid_current_password: $t('the_current_password_is_incorrect'), invalid_password: $t('use_15_to_128_characters_with'), local_credentials_required: $t('the_password_is_managed_by_your'), recent_login_required: $t('sign_in_again_with_sso_then'), sso_local_accounts_blocked: $t('creating_local_credentials_is_disabled'), local_credentials_conflict: $t('username_unavailable_or_account_already'), try_later: $t('too_many_attempts_try_again_in') } as Record<string,string>)[code] ?? $t('operation_not_possible_try_again'));
      }
      return true;
    } catch (cause) { error = cause instanceof Error ? cause.message : $t('operation_failed'); return false; }
    finally { busy = false; currentPassword = ''; newPassword = ''; confirmation = ''; }
  }
  async function change(event: SubmitEvent) {
    event.preventDefault();
    if (newPassword !== confirmation) { error = $t('the_two_new_passwords_must_be'); return; }
    if (await mutate($session?.user.sso ? '/api/v1/account/local-credentials' : '/api/v1/account/password', $session?.user.sso ? 'POST' : 'PUT', $session?.user.sso ? {login,password:newPassword} : { currentPassword, newPassword })) window.location.reload();
  }
</script>
{#snippet passwordForm()}
  <form onsubmit={change}>
    {#if $session?.user.sso}<p>{$t('sign_in_again_with_sso_before')}</p><label>{$t('local_username')}<input required minlength="3" maxlength="64" pattern="[a-z0-9._-]+" autocomplete="username" bind:value={login} disabled={busy} /></label>
    {:else}<label>{$t('current_password')}<input type="password" autocomplete="current-password" required maxlength="512" bind:value={currentPassword} disabled={busy} /></label>{/if}
    <label>{$t('new_password')}<input type="password" autocomplete="new-password" required minlength="15" maxlength="128" bind:value={newPassword} disabled={busy} /></label>
    <label>{$t('confirm_the_new_password')}<input type="password" autocomplete="new-password" required minlength="15" maxlength="128" bind:value={confirmation} disabled={busy} /></label>
    {#if !$session?.user.sso}<p>{$t('all_your_sessions_will_be_signed')}</p>{/if}
    {#if error}<p role="alert">{error}</p>{/if}
    <div class="buttons"><button type="submit" disabled={busy}>{$session?.user.sso ? $t('create_my_local_credentials') : $t('change_the_password')}</button><button type="button" disabled={busy} onclick={() => { editing = false; error = ''; }}>{$t('cancel')}</button></div>
  </form>
{/snippet}

{#if mode === 'security'}
  <SettingGroup title={$t('settings_nav_security')}>
    <SettingRow label={$t('password')} hint={$session?.user.sso ? $t('your_password_is_managed_by_your') : ''} editor={editing ? passwordForm : undefined}>
      {#if !editing && (!$session?.user.sso || canCreate)}<button type="button" class="action" aria-label={`${$t('edit')} : ${$t('password')}`} onclick={() => (editing = true)}>{$t('edit')}</button>{/if}
    </SettingRow>
    {#if !$session?.user.sso}<TwoFactorSettings />{/if}
    <AccountPinSettings />
  </SettingGroup>
{:else}
  <section><QuickConnectApprove /><DeviceSessions /></section>
{/if}

<style>
  section { display: grid; gap: 12px; margin-top: 24px; min-width: 0; }
</style>
