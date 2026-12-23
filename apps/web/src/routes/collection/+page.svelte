<script lang="ts">
  import { page } from '$app/state';
  import { resolve } from '$app/paths';
  import Navbar from '../../lib/ui/Navbar.svelte';
  import Icon from '../../lib/ui/Icon.svelte';
  import Poster from '../../lib/catalog/Poster.svelte';
  import CatalogSkeleton from '../../lib/catalog/CatalogSkeleton.svelte';
  import { localizedTitle, type Work } from '../../lib/catalog/api';
  import { loadCollection, nextFilm } from '../../lib/catalog/collection';
  import { historyByWorkId, loadHistory } from '../../lib/catalog/watch-state';
  import { session } from '../../lib/auth/session';
  import { locale, t } from '../../lib/i18n';

  const id = $derived((page.url.searchParams.get('id') ?? '').trim());
  let films = $state<Work[]>([]);
  let loading = $state(true);
  let historyReady = $state(false);
  let error = $state('');
  let attempt = $state(0);

  const name = $derived(films.find(film => film.collection?.name)?.collection?.name ?? $t('collection_label'));
  const watched = $derived(films.filter(film => $historyByWorkId.get(film.id)?.watched).length);
  const next = $derived(nextFilm(films, $historyByWorkId));
  const started = $derived(films.some(film => { const seen = $historyByWorkId.get(film.id); return Boolean(seen && (seen.watched || seen.position > 0)); }));
  const filmUrl = (film: Work) => resolve(`films/?work=${encodeURIComponent(film.id)}` as 'films/');

  $effect(() => {
    const collection = id;
    // Another account sees other films and has another history.
    void $session;
    void attempt;
    films = []; error = ''; historyReady = false; loading = Boolean(collection);
    if (!collection) return;
    const controller = new AbortController();
    void loadHistory().catch(() => {}).then(() => { if (!controller.signal.aborted) historyReady = true; });
    loadCollection(collection, controller.signal)
      .then(found => { if (!controller.signal.aborted) films = found; })
      .catch(cause => { if (!controller.signal.aborted) error = cause instanceof Error ? cause.message : $t('unable_to_load_the_works_try'); })
      .finally(() => { if (!controller.signal.aborted) loading = false; });
    return () => controller.abort();
  });
</script>

<svelte:head><title>{name}</title></svelte:head>
<Navbar section="films" />
<main>
  {#if loading}
    <CatalogSkeleton label={$t('loading_works')} />
  {:else if error}
    <p class="status error" role="alert">{error} <button type="button" onclick={() => attempt++}>{$t('request_retry')}</button></p>
  {:else if !films.length}
    <h1>{$t('collection_label')}</h1>
    <p class="status">{$t('collection_empty')} <a href={resolve('films/')}>{$t('back_to_library')}</a></p>
  {:else}
    <header>
      <p class="eyebrow">{$t('collection_label')}</p>
      <h1>{name}</h1>
      {#if historyReady}
        <p class="progress">{$t('collection_progress', { watched, count: films.length })}</p>
        {#if next}
          <!-- Opens the film's page: no play icon, it does not start anything. -->
          <!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- filmUrl resolves it. -->
          <a class="next" href={filmUrl(next)}><span>{$t(started ? 'collection_continue' : 'collection_start', { title: localizedTitle(next, $locale) })}</span><Icon name="arrow" size={18} /></a>
        {:else}
          <p class="status">{$t('collection_done')}</p>
        {/if}
      {/if}
    </header>
    <div class="films">
      {#each films as film, index (film.id)}
        <Poster work={film} href={filmUrl(film)} eager={index < 8} />
      {/each}
    </div>
  {/if}
</main>

<style>
  main { max-width: var(--maxw); min-height: 75vh; margin: 0 auto; padding: 32px var(--gutter) 80px; }
  header { margin-bottom: 32px; }
  .eyebrow { margin: 0; color: var(--mu); font-size: 12px; font-weight: 700; letter-spacing: 0.07em; text-transform: uppercase; }
  h1 { margin: 4px 0 8px; color: var(--tx); font-size: clamp(32px, 4vw, calc(44px * var(--ui-scale, 1))); font-weight: 800; line-height: 1.05; letter-spacing: -0.03em; overflow-wrap: anywhere; }
  .progress, .status { margin: 0; color: var(--mu); font-size: 15px; line-height: 1.6; }
  .error { color: var(--err); }
  .next { display: inline-flex; align-items: center; gap: 10px; max-width: 100%; min-height: 48px; margin-top: 18px; padding: 8px 22px; border-radius: var(--r-md); background: var(--btn); color: var(--btn-tx); font-size: 15px; font-weight: 700; }
  .next span { min-width: 0; overflow-wrap: anywhere; }
  .next:hover { opacity: 0.9; }
  .status a { color: var(--tx); font-weight: 700; }
  button { min-height: 44px; padding: 8px 18px; border: 0; border-radius: var(--r-md); background: var(--pn-2); color: var(--tx); font: inherit; font-weight: 700; cursor: pointer; }
  a:focus-visible, button:focus-visible { outline: 2px solid var(--ac); outline-offset: 3px; }
  /* Same card size as the catalogue grid, account preference included. */
  .films { display: grid; grid-template-columns: repeat(auto-fill, minmax(var(--poster-width, clamp(150px, 12vw, 190px)), 1fr)); gap: var(--card-row-gap, 28px) var(--card-gap, 16px); }
  @media (max-width: 600px) { .films { grid-template-columns: repeat(var(--mobile-card-columns, 3), minmax(0, 1fr)); gap: var(--card-row-gap, 18px) var(--card-gap, 10px); } }
</style>
