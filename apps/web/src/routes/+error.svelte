<script lang="ts">
  import { page } from '$app/state';
  import { resolve } from '$app/paths';
  import Navbar from '../lib/ui/Navbar.svelte';
  import Icon from '../lib/ui/Icon.svelte';
  import { t } from '../lib/i18n';

  const missing = $derived(page.status === 404);
</script>

<svelte:head><title>{missing ? $t('page_not_found') : $t('page_failed')}</title></svelte:head>
<Navbar />
<main>
  <Icon name={missing ? 'search' : 'alert'} size={36} />
  <h1>{missing ? $t('page_not_found') : $t('page_failed')}</h1>
  <p>{missing ? $t('page_not_found_hint') : $t('page_failed_hint')}</p>
  <div class="actions">
    {#if !missing}<button type="button" onclick={() => location.reload()}>{$t('retry')}</button>{/if}
    <a class:primary={missing} href={resolve('/')}>{$t('back_to_library')}</a>
  </div>
</main>

<style>
  main { display: grid; justify-items: center; align-content: center; gap: 12px; min-height: 60dvh; padding: 48px var(--gutter); color: var(--mu); text-align: center; }
  h1 { margin: 8px 0 0; font-size: clamp(26px, 4vw, 38px); font-weight: 800; letter-spacing: -0.03em; color: var(--tx); }
  p { margin: 0; max-width: 48ch; font-size: 15px; line-height: 1.6; }
  .actions { display: flex; flex-wrap: wrap; justify-content: center; gap: 10px; margin-top: 12px; }
  a, button { display: inline-flex; align-items: center; height: 48px; padding: 0 22px; border: 0; border-radius: var(--r-md); background: var(--pn-2); color: var(--tx); font-size: 15px; font-weight: 700; }
  button, .primary { background: var(--btn); color: var(--btn-tx); }
  a:hover, button:hover { opacity: 0.9; }
</style>
