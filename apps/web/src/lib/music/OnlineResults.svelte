<script lang="ts">
  import type { LibraryTrack } from './library.svelte';
  import { missingFrom, onlineServices, searchOnline, type OnlineService } from './online';
  import TrackList from './TrackList.svelte';
  import { t } from '../i18n';

  /**
   * What online services know of a search, below the library: it never waits for them. `pending` holds back
   * "no result" until they have answered. `partial`: `local` is one library, the title may be in another.
   */
  let { q, local, partial = false, count = $bindable(0), pending = $bindable(true) }: {
    q: string; local: readonly LibraryTrack[]; partial?: boolean; count?: number; pending?: boolean;
  } = $props();

  let services = $state.raw<OnlineService[]>([]);
  /** Services being asked, as far as the last answer tells. */
  let searching = $state<string[]>([]);
  let failed = $state(false);
  let attempt = $state(0);
  const shown = $derived(services.map(service => ({ ...service, tracks: missingFrom(local, service.tracks) })).filter(service => service.failed || service.tracks.length));
  $effect(() => { count = shown.reduce((sum, service) => sum + service.tracks.length, 0); });

  $effect(() => {
    const words = q;
    void attempt;
    services = [];
    failed = false;
    const known = onlineServices();
    searching = [];
    pending = [...words].length > 1 && known?.length !== 0;
    if ([...words].length < 2) return;
    searching = known ?? [];
    const controller = new AbortController();
    // Longer than the library's own delay: a service is asked once the words are settled.
    const timer = setTimeout(() => {
      searchOnline(words, controller.signal)
        .then(found => { if (!controller.signal.aborted) services = found; })
        .catch(() => { if (!controller.signal.aborted) failed = true; })
        .finally(() => { if (!controller.signal.aborted) { searching = []; pending = false; } });
    }, 400);
    return () => { clearTimeout(timer); controller.abort(); };
  });
</script>

{#snippet retry(names: string)}
  <p role="alert">{$t('online_failed', { service: names })} <button type="button" onclick={() => attempt += 1}>{$t('retry')}</button></p>
{/snippet}

{#if searching.length}
  <section class="online" role="status"><p>{$t('online_searching', { service: searching.join(', ') })}</p></section>
{:else if failed && onlineServices()?.length}
  <section class="online">{@render retry(onlineServices()!.join(', '))}</section>
{/if}
{#each shown as service (service.id)}
  <section class="online">
    <h2>{$t('online_on', { service: service.name })}</h2>
    {#if service.failed}{@render retry(service.name)}
    {:else}{#if !partial}<p>{$t('online_hint')}</p>{/if}<TrackList tracks={service.tracks} layout="library" />{/if}
  </section>
{/each}

<style>
  .online + .online { margin-top: 44px; }
  /* Mixes last for hours: every row keeps the same columns. */
  .online :global(.duration) { min-width: 56px; }
  h2 { margin: 0 0 4px; font-size: 22px; font-weight: 800; letter-spacing: -0.02em; }
  p { margin: 0 0 18px; color: var(--mu); font-size: 14px; font-weight: 500; line-height: 1.5; }
  button { min-height: 36px; padding: 0 14px; border: 0; border-radius: var(--r-md); background: var(--pn-2); color: var(--tx); font: inherit; font-weight: 700; cursor: pointer; }
  button:hover { background: var(--pn-3); }
</style>
