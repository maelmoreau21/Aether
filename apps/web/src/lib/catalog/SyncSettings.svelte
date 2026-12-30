<script lang="ts">
  import { session } from '../auth/session';
  import SettingGroup from '../ui/SettingGroup.svelte';
  import SettingRow from '../ui/SettingRow.svelte';
  import { t, fmt, type TranslationKey } from '../i18n';

  type Direction = 'both' | 'import' | 'export';
  interface Link { account: string; direction: Direction; checkedAt: number | null; running: boolean; problem: 'down' | 'denied' | null; matched: number; unmatched: number }
  interface Journal { id: string; name: string; direction: Direction; createdAt: number }
  interface Status { canConfigure: boolean; server: { name: string; url: string | null } | null; link: Link | null; journals: Journal[] }

  let status = $state<Status | null>(null);
  let busy = $state(false);
  let error = $state('');
  let address = $state('');
  let editing = $state(false);
  let wanted = $state<Direction>('both');
  let asked = $state<{ code: string; server: string } | null>(null);

  const link = $derived(status?.link ?? null);
  const server = $derived(status?.server ?? null);
  const failures: Record<string, TranslationKey> = {
    jellyfin_unreachable: 'sync_unreachable',
    connection_failed: 'sync_unreachable',
    connection_dns_failed: 'sync_unreachable',
    connection_dns_timeout: 'sync_unreachable',
    connection_address_forbidden: 'sync_unreachable',
    invalid_connection_url: 'sync_bad_address',
    not_jellyfin: 'sync_not_jellyfin',
    jellyfin_too_old: 'sync_too_old',
    quick_connect_off: 'sync_quick_connect_off',
    code_expired: 'sync_code_expired'
  };

  async function call<T>(path: string, method = 'GET', body?: unknown): Promise<T> {
    const response = await fetch(path, {
      method, cache: 'no-store', credentials: 'same-origin', signal: AbortSignal.timeout(30000),
      headers: method === 'GET' ? {} : { 'content-type': 'application/json', 'x-csrf-token': $session?.csrfToken ?? '' },
      body: body === undefined ? undefined : JSON.stringify(body)
    });
    if (!response.ok) {
      const code = (await response.json().catch(() => null))?.error as string | undefined;
      throw Object.assign(new Error($t((code && failures[code]) || 'operation_not_possible_try_again')), { code });
    }
    return response.status === 200 ? response.json() : (undefined as T);
  }
  async function load() {
    status = await call<Status>('/api/v1/account/sync');
  }
  async function run(action: () => Promise<unknown>) {
    if (busy) return;
    busy = true; error = '';
    try { await action(); }
    catch (cause) { error = cause instanceof Error && 'code' in cause ? cause.message : $t('operation_not_possible_try_again'); }
    // A refused choice goes back to the saved one.
    finally { await load().catch(() => {}); busy = false; }
  }
  $effect(() => {
    if ($session?.user.id) void load().catch(() => (error = $t('settings_load_failed')));
  });

  const jellyfin = '/api/v1/account/sync/jellyfin';
  const begin = () => run(async () => { asked = await call(`${jellyfin}/start`, 'POST', { direction: wanted }); });
  const saveAddress = (event: SubmitEvent) => {
    event.preventDefault();
    return run(async () => { await call('/api/v1/admin/sync/jellyfin', 'PUT', { url: address }); editing = false; });
  };
  const forget = () => run(async () => { await call('/api/v1/admin/sync/jellyfin', 'DELETE'); editing = false; });

  // The member types the code in Jellyfin, on this device or another; then the first copy runs.
  const waiting = $derived(asked !== null || (link?.running ?? false));
  $effect(() => {
    if (!waiting) return;
    let calling = false;
    const timer = setInterval(async () => {
      if (document.hidden || calling) return;
      calling = true;
      try {
        if (asked) {
          const answer = await call<{ status: string }>(`${jellyfin}/poll`, 'POST');
          if (answer.status !== 'linked') return;
          asked = null;
        }
        await load();
      } catch (cause) {
        // A passing cut does not lose the code; only its end does.
        if (cause instanceof Error && 'code' in cause && cause.code === 'code_expired') { asked = null; error = cause.message; }
      } finally { calling = false; }
    }, 3000);
    return () => clearInterval(timer);
  });

  const progress = $derived(
    !link ? '' :
    link.problem === 'denied' ? $t('sync_denied') :
    link.problem === 'down' ? $t('sync_down') :
    link.running || !link.checkedAt ? $t('sync_running') :
    [$t('sync_done', { date: $fmt.dateTime(link.checkedAt), count: link.matched }), link.unmatched ? $t('sync_unmatched', { count: link.unmatched }) : ''].join(' ')
  );
</script>

{#snippet directions(id: string, name: string, value: Direction, change: (next: Direction) => void)}
  <select {id} {value} disabled={busy} onchange={event => change(event.currentTarget.value as Direction)}>
    <option value="both">{$t('sync_both')}</option>
    <option value="import">{$t('sync_import', { name })}</option>
    <option value="export">{$t('sync_export', { name })}</option>
  </select>
{/snippet}

{#snippet addressEditor()}
    <form onsubmit={saveAddress}>
      <label>{$t('sync_address')}<input type="url" bind:value={address} required maxlength="300" placeholder="http://192.168.1.10:8096" autocapitalize="none" autocomplete="off" spellcheck="false" disabled={busy} /></label>
      <p>{$t('sync_address_note')}</p>
      <div class="buttons">
        <button type="submit" disabled={busy || !address.trim()}>{$t('save')}</button>
        <button type="button" disabled={busy} onclick={() => { editing = false; error = ''; }}>{$t('cancel')}</button>
        {#if server}<button type="button" disabled={busy} onclick={forget}>{$t('sync_forget')}</button>{/if}
      </div>
    </form>
{/snippet}

{#snippet codeEditor()}
  {#if asked}
    <p>{$t('sync_type_code', { name: asked.server })}</p>
    <p class="code" aria-live="polite">{asked.code}</p>
    <p role="status">{$t('sync_waiting')}</p>
    <div class="buttons"><button type="button" onclick={() => (asked = null)}>{$t('cancel')}</button></div>
  {/if}
{/snippet}

{#if status}
  <SettingGroup title="Jellyfin" note={$t('sync_jellyfin_note')}>
    {#if status.canConfigure}
      <SettingRow label={$t('sync_server')} hint={server ? `${server.name} · ${server.url}` : $t('sync_server_missing')} editor={editing ? addressEditor : undefined}>
        <button class="action" type="button" disabled={busy || editing} onclick={() => { address = server?.url ?? ''; editing = true; error = ''; }}>{server ? $t('edit') : $t('sync_add_server')}</button>
      </SettingRow>
    {:else if !server}
      <p class="empty">{$t('sync_ask_administrator')}</p>
    {/if}
    {#if server && link}
      <SettingRow label={$t('sync_linked_to', { account: link.account })} hint={progress} editor={asked ? codeEditor : undefined}>
        {#if link.problem === 'denied'}
          <button class="action" type="button" disabled={busy || asked !== null} onclick={() => { wanted = link.direction; void begin(); }}>{$t('sync_link_again')}</button>
        {:else}
          <button class="action" type="button" disabled={busy || link.running} onclick={() => run(() => call(`${jellyfin}/run`, 'POST'))}>{$t('sync_now')}</button>
        {/if}
        <button class="action" type="button" disabled={busy} onclick={() => run(() => call(jellyfin, 'DELETE'))}>{$t('sync_unlink')}</button>
      </SettingRow>
      <SettingRow label={$t('sync_direction')} hint={$t('sync_rules', { name: 'Jellyfin' })}>
        {#snippet children(id)}{@render directions(id, 'Jellyfin', link.direction, next => void run(() => call(jellyfin, 'PUT', { direction: next })))}{/snippet}
      </SettingRow>
    {:else if server}
      <SettingRow label={$t('sync_direction')} hint={$t('sync_rules', { name: 'Jellyfin' })}>
        {#snippet children(id)}{@render directions(id, 'Jellyfin', wanted, next => (wanted = next))}{/snippet}
      </SettingRow>
      <SettingRow label={$t('sync_my_account')} hint={$t('sync_no_password')} editor={asked ? codeEditor : undefined}>
        <button class="action" type="button" disabled={busy || asked !== null} onclick={begin}>{$t('sync_link')}</button>
      </SettingRow>
    {/if}
  </SettingGroup>
{/if}
{#if error}<p class="failed" role="alert">{error}</p>{/if}
{#if status}
  <SettingGroup title={$t('sync_journals')} note={$t('sync_journals_note')}>
    {#each status.journals as journal (journal.id)}
      <SettingRow label={journal.name} hint={$t('sync_since', { date: $fmt.dateTime(journal.createdAt) })}>
        {#snippet children(id)}{@render directions(id, $t('sync_journal'), journal.direction, next => void run(() => call(`/api/v1/account/sync/journals/${encodeURIComponent(journal.id)}`, 'PUT', { direction: next })))}{/snippet}
      </SettingRow>
    {:else}
      <p class="empty">{$t('sync_no_journal')}</p>
    {/each}
  </SettingGroup>
{/if}

<style>
  .empty { margin: 0; padding: 18px 20px; color: var(--mu); font-size: 14px; line-height: 1.6; }
  .code { font-family: var(--font-mono); font-size: 40px; font-weight: 800; letter-spacing: 0.14em; line-height: 1.5; color: var(--tx); }
  .failed { margin: -16px 0 32px; padding: 12px 14px; border-radius: var(--r-sm); background: var(--err-soft); color: var(--err); font-size: 14px; font-weight: 600; }
</style>
