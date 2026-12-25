<script lang="ts">
  import { onMount } from 'svelte';
  import { session } from './session';
  import { createPasskey, passkeysSupported } from './webauthn';
  import SettingRow from '../ui/SettingRow.svelte';
  import { t } from '../i18n';

  interface Passkey { id: string; name: string; createdAt: number; lastUsedAt: number | null }
  interface Status { localAccount: boolean; totpEnabled: boolean; recoveryCodesLeft: number; passkeys: Passkey[] }
  interface Enrolment { secret: string; uri: string; qrWidth: number; qrModules: boolean[] }

  let status = $state<Status | null>(null);
  let password = $state('');
  let code = $state('');
  let passkeyName = $state('');
  let enrolment = $state<Enrolment | null>(null);
  let recoveryCodes = $state<string[]>([]);
  let error = $state('');
  let busy = $state(false);
  let canUsePasskeys = $state(false);

  const qrPath = $derived(enrolment?.qrModules.flatMap((dark, index) => dark ? [$t('m_h1v1h_1z', { value: index % enrolment!.qrWidth + 4, value2: Math.floor(index / enrolment!.qrWidth) + 4 })] : []).join('') ?? '');

  const messages = (): Record<string, string> => ({
    invalid_current_password: $t('the_current_password_is_incorrect'),
    invalid_code: $t('mfa_code_incorrect'),
    totp_setup_expired: $t('mfa_setup_expired_start_again'),
    totp_already_enabled: $t('mfa_already_enabled'),
    passkey_limit: $t('passkey_limit_reached'),
    passkey_rejected: $t('passkey_already_registered'),
    invalid_passkey: $t('passkey_not_recognised'),
    unsupported_algorithm: $t('passkey_unsupported'),
    try_later: $t('too_many_attempts_try_again_in')
  });

  async function load() {
    const response = await fetch('/api/v1/account/security', { cache: 'no-store' }).catch(() => null);
    if (response?.ok) status = await response.json();
  }
  onMount(() => { canUsePasskeys = passkeysSupported(); void load(); });

  async function call<T>(path: string, method: string, body?: unknown): Promise<T> {
    const response = await fetch(path, {
      method, cache: 'no-store',
      headers: { 'content-type': 'application/json', 'x-csrf-token': $session?.csrfToken ?? '' },
      body: body === undefined ? undefined : JSON.stringify(body)
    });
    if (!response.ok) {
      const failure = (await response.json().catch(() => null))?.error as string | undefined;
      throw new Error((failure && messages()[failure]) || $t('operation_not_possible_try_again'));
    }
    return response.status === 204 ? (undefined as T) : response.json();
  }

  async function run(action: () => Promise<void>) {
    if (busy) return;
    error = ''; busy = true;
    try { await action(); }
    catch (cause) { error = cause instanceof DOMException ? $t('passkey_cancelled_or_unavailable') : cause instanceof Error ? cause.message : $t('operation_failed'); }
    finally { busy = false; password = ''; code = ''; }
  }

  /** What the password is being asked for; every security change needs it. */
  type Change = 'totp' | 'codes' | 'disable' | 'passkey' | { remove: string; name: string };
  let change = $state<Change | null>(null);
  const forPasskeys = $derived(change === 'passkey' || (typeof change === 'object' && change !== null));
  const changeLabel = $derived(change === 'totp' ? $t('continue_action') : change === 'codes' ? $t('new_recovery_codes') : change === 'disable' ? $t('disable_two_factor') : change === 'passkey' ? $t('add_a_passkey') : $t('remove'));
  function ask(next: Change) { change = next; error = ''; password = ''; recoveryCodes = []; }
  function cancel() { change = null; enrolment = null; error = ''; password = ''; code = ''; }

  const confirm = (event: SubmitEvent) => {
    event.preventDefault();
    return run(async () => {
      if (change === 'totp') { enrolment = await call<Enrolment>('/api/v1/account/security/totp/setup', 'POST', { password }); return; }
      if (change === 'disable') await call('/api/v1/account/security/totp/disable', 'POST', { password });
      else if (change === 'codes') recoveryCodes = (await call<{ recoveryCodes: string[] }>('/api/v1/account/security/recovery-codes', 'POST', { password })).recoveryCodes;
      else if (change === 'passkey') {
        const options = await call<Parameters<typeof createPasskey>[0]>('/api/v1/account/security/passkeys/options', 'POST', { password });
        const credential = await createPasskey(options);
        await call('/api/v1/account/security/passkeys', 'POST', { ...credential, name: passkeyName.trim() || undefined });
        passkeyName = '';
      } else if (change) await call(`/api/v1/account/security/passkeys/${encodeURIComponent(change.remove)}`, 'DELETE', { password });
      change = null;
      await load();
    });
  };
  const confirmTotp = (event: SubmitEvent) => { event.preventDefault(); return run(async () => { recoveryCodes = (await call<{ recoveryCodes: string[] }>('/api/v1/account/security/totp/confirm', 'POST', { code: code.replace(/\s/g, '') })).recoveryCodes; enrolment = null; change = null; await load(); }); };
  const date = (seconds: number) => new Date(seconds * 1000).toLocaleDateString();
</script>

{#snippet passwordForm()}
  <form onsubmit={confirm}>
    {#if typeof change === 'object' && change}<p>{$t('passkey_removed_question', { name: change.name })}</p>{/if}
    {#if change === 'passkey'}<label>{$t('passkey_name')}<input maxlength="64" bind:value={passkeyName} disabled={busy} /></label>{/if}
    <label>{$t('current_password')}<input type="password" autocomplete="current-password" required maxlength="512" bind:value={password} disabled={busy} /></label>
    {#if error}<p role="alert">{error}</p>{/if}
    <div class="buttons"><button type="submit" disabled={busy || !password}>{changeLabel}</button><button type="button" disabled={busy} onclick={cancel}>{$t('cancel')}</button></div>
  </form>
{/snippet}

{#snippet totpEditor()}
  {#if recoveryCodes.length}
    <div class="codes" role="status">
      <strong>{$t('recovery_codes_shown_once')}</strong>
      <ul>{#each recoveryCodes as recovery (recovery)}<li><code>{recovery}</code></li>{/each}</ul>
      <div class="buttons"><button type="button" onclick={() => (recoveryCodes = [])}>{$t('menu_done')}</button></div>
    </div>
  {:else if enrolment}
    <form onsubmit={confirmTotp}>
      <p>{$t('scan_this_qr_code_with_your')}</p>
      <svg class="qr" viewBox={`0 0 ${enrolment.qrWidth + 8} ${enrolment.qrWidth + 8}`} role="img" aria-label={$t('authenticator_qr_code')} shape-rendering="crispEdges"><path class="qr-background" d={`M0 0h${enrolment.qrWidth + 8}v${enrolment.qrWidth + 8}H0z`} /><path d={qrPath} /></svg>
      <p>{$t('or_enter_this_key_manually')} <code class="secret">{enrolment.secret}</code></p>
      <label>{$t('authenticator_app_code')}<input autocomplete="one-time-code" inputmode="numeric" maxlength="7" required bind:value={code} disabled={busy} /></label>
      {#if error}<p role="alert">{error}</p>{/if}
      <div class="buttons"><button type="submit" disabled={busy}>{$t('enable_two_factor')}</button><button type="button" onclick={cancel} disabled={busy}>{$t('cancel')}</button></div>
    </form>
  {:else}{@render passwordForm()}{/if}
{/snippet}

{#snippet passkeyEditor()}
  {#if status?.passkeys.length}
    <ul class="keys">
      {#each status.passkeys as key (key.id)}
        <li><span><strong>{key.name}</strong> · {$t('passkey_added_on', { value: date(key.createdAt) })}{#if key.lastUsedAt} · {$t('passkey_last_used', { value: date(key.lastUsedAt) })}{/if}</span><button type="button" aria-label={`${$t('remove')} : ${key.name}`} disabled={busy} onclick={() => ask({ remove: key.id, name: key.name })}>{$t('remove')}</button></li>
      {/each}
    </ul>
  {/if}
  {#if forPasskeys}{@render passwordForm()}{/if}
{/snippet}

{#if status?.localAccount}
  {@const editingTotp = Boolean(recoveryCodes.length || enrolment || (change && !forPasskeys))}
  <SettingRow
    label={$t('authenticator_app')}
    hint={status.totpEnabled ? $t('two_factor_enabled_codes_left', { value: status.recoveryCodesLeft }) : $t('two_factor_explanation')}
    editor={editingTotp ? totpEditor : undefined}
  >
    {#if !editingTotp}
      {#if status.totpEnabled}
        <button type="button" class="action" onclick={() => ask('codes')}>{$t('new_recovery_codes')}</button>
        <button type="button" class="action" aria-label={`${$t('disable_two_factor')} : ${$t('authenticator_app')}`} onclick={() => ask('disable')}>{$t('disable_two_factor')}</button>
      {:else}<button type="button" class="action" aria-label={`${$t('set_up')} : ${$t('authenticator_app')}`} onclick={() => ask('totp')}>{$t('set_up')}</button>{/if}
    {/if}
  </SettingRow>
  <SettingRow
    label={$t('passkeys')}
    hint={canUsePasskeys ? $t('passkeys_explanation') : $t('passkey_unsupported')}
    editor={forPasskeys || status.passkeys.length ? passkeyEditor : undefined}
  >
    {#if canUsePasskeys && !forPasskeys}<button type="button" class="action" aria-label={$t('add_a_passkey')} onclick={() => ask('passkey')}>{$t('sched_add')}</button>{/if}
  </SettingRow>
{/if}

<style>
  .qr { width: 200px; max-width: 100%; height: auto; border-radius: var(--r-sm); }
  .qr path { fill: #000; }
  .qr .qr-background { fill: #fff; }
  code { font-family: var(--font-mono); font-size: 14px; color: var(--tx); }
  .secret { overflow-wrap: anywhere; }
  .codes { display: grid; gap: 12px; padding: 16px; border-radius: var(--r-sm); background: var(--pn); color: var(--tx); }
  .codes ul { display: grid; grid-template-columns: repeat(auto-fill, minmax(130px, 1fr)); gap: 6px; margin: 0; padding: 0; list-style: none; }
  .keys { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  .keys + :global(form) { margin-top: 16px; }
  .keys li { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; justify-content: space-between; min-width: 0; padding: 8px 8px 8px 14px; border-radius: var(--r-sm); background: var(--pn); }
  .keys strong { color: var(--tx); }
</style>
