<script lang="ts">
  import { onMount } from 'svelte';
  import { session } from './session';
  import SettingRow from '../ui/SettingRow.svelte';
  import { t } from '../i18n';
  import { loadAccounts, setAccountPin } from './accounts';

  let hasPin = $state(false);
  let pin = $state('');
  let busy = $state(false);
  let editing = $state(false);
  let message = $state('');
  let error = $state('');

  onMount(() => {
    void loadAccounts()
      .then((device) => { hasPin = device.accounts.some((account) => account.current && account.hasPin); })
      .catch(() => undefined);
  });

  async function apply(next: string | null) {
    const user = $session?.user.id;
    if (!user || busy) return;
    busy = true; message = ''; error = '';
    try {
      await setAccountPin($session?.csrfToken ?? '', user, next);
      hasPin = next !== null;
      pin = '';
      editing = false;
      message = next === null ? $t('accounts_pin_removed') : $t('accounts_pin_saved');
    } catch (cause) {
      error = cause instanceof Error ? cause.message : $t('accounts_unavailable');
    } finally {
      busy = false;
    }
  }

  function save(event: SubmitEvent) {
    event.preventDefault();
    if (!/^[0-9]{4,6}$/.test(pin)) { error = $t('accounts_pin_format'); return; }
    void apply(pin);
  }
</script>

{#snippet form()}
  <form onsubmit={save}>
    <label>{$t('accounts_pin_new')}
      <input class="pin" type="password" inputmode="numeric" autocomplete="off" pattern={'[0-9]{4,6}'} minlength="4" maxlength="6" required bind:value={pin} disabled={busy} />
    </label>
    {#if error}<p role="alert">{error}</p>{/if}
    <div class="buttons">
      <button type="submit" disabled={busy}>{$t('accounts_pin_save')}</button>
      {#if hasPin}<button type="button" disabled={busy} onclick={() => apply(null)}>{$t('accounts_pin_remove')}</button>{/if}
      <button type="button" disabled={busy} onclick={() => { editing = false; error = ''; pin = ''; }}>{$t('cancel')}</button>
    </div>
  </form>
{/snippet}

<SettingRow label={$t('accounts_pin_section')} hint={$t('accounts_pin_help')} editor={editing ? form : undefined}>
  {#if !editing}
    <span class="state" role="status">{message || (hasPin ? $t('accounts_pin_active') : '')}</span>
    <button type="button" class="action" aria-label={`${$t(hasPin ? 'edit' : 'set_up')} : ${$t('accounts_pin_section')}`} onclick={() => { editing = true; message = ''; }}>{$t(hasPin ? 'edit' : 'set_up')}</button>
  {/if}
</SettingRow>

<style>
  .state { color: var(--mu); font-size: 13px; }
  .pin { max-width: 180px; letter-spacing: 0.3em; }
</style>
