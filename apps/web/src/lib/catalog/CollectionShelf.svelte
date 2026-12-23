<script lang="ts">
  import { resolve } from '$app/paths';
  import type { Work } from './api';
  import { loadCollection } from './collection';
  import MediaShelf from '../ui/MediaShelf.svelte';
  import Poster from './Poster.svelte';
  import { t } from '../i18n';

  // The saga of the open film, in release order. Nothing is shown when the library holds this film only.
  let { work }: { work: Work } = $props();
  let films = $state<Work[]>([]);
  const id = $derived(work.synthetic ? '' : work.collection?.id?.trim() ?? '');

  $effect(() => {
    const collection = id;
    films = [];
    if (!collection) return;
    const controller = new AbortController();
    loadCollection(collection, controller.signal)
      .then(found => { if (!controller.signal.aborted) films = found; })
      .catch(() => { /* The page stays useful without this shelf. */ });
    return () => controller.abort();
  });
</script>

{#if films.length > 1}
  <div class="collection-shelf">
    <MediaShelf
      title={work.collection?.name || $t('collection_label')}
      viewAllHref={resolve(`collection/?id=${encodeURIComponent(id)}` as 'collection/')}
      viewAllLabel={$t('collection_view')}
    >
      {#each films as film (film.id)}
        <Poster work={film} href={resolve(`films/?work=${encodeURIComponent(film.id)}` as 'films/')} />
      {/each}
    </MediaShelf>
  </div>
{/if}

<style>
  .collection-shelf { margin-top: 40px; }
</style>
