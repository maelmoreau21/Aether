<script lang="ts">
  import { t } from '../i18n';

  /** What replaces a list that has nothing to show yet: loading, failure, no result or empty library. */
  let { list, searching = false, favorites = false, shape = 'rows' }: {
    list: { ready: boolean; failed: boolean; loading: boolean; more: () => unknown };
    searching?: boolean; favorites?: boolean; shape?: 'rows' | 'covers';
  } = $props();
</script>

{#if list.failed}
  <div class="message" role="alert"><h2>{$t('loading_impossible')}</h2><button type="button" onclick={() => list.more()}>{$t('retry')}</button></div>
{:else if list.ready && !list.loading}
  <div class="message"><h2>{$t(searching ? 'no_results' : favorites ? 'music_no_favorites' : 'music_empty')}</h2><p>{$t(searching ? 'try_another_search' : favorites ? 'music_no_favorites_hint' : 'music_setup')}</p></div>
{:else}
  <div role="status"><span class="sr-only">{$t('music_loading')}</span>
    <div class="skeletons {shape}" aria-hidden="true">{#each Array(shape === 'covers' ? 12 : 8).keys() as index (index)}<span class="skeleton"></span>{/each}</div>
  </div>
{/if}

<style>
  .message { max-width: 52ch; margin: 0 auto; padding: 72px 16px; text-align: center; }
  h2 { margin: 0; font-size: 22px; font-weight: 800; letter-spacing: -0.02em; }
  p { margin: 8px 0 0; color: var(--mu); line-height: 1.6; }
  button { min-height: 44px; margin-top: 18px; padding: 0 22px; border: 0; border-radius: var(--r-md); background: var(--btn); color: var(--btn-tx); font: inherit; font-weight: 700; cursor: pointer; }
  .skeletons { display: grid; gap: 8px; }
  .rows span { height: 52px; border-radius: var(--r-sm); }
  .covers { grid-template-columns: repeat(auto-fill, minmax(var(--poster-base, 170px), 1fr)); gap: 32px 20px; }
  .covers span { aspect-ratio: 1; border-radius: var(--r-sm); }
  @media (max-width: 639px) { .covers { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 24px 16px; } }
</style>
