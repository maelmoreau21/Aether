<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from '../ui/Icon.svelte';
  import { t } from '../i18n';

  let { nextTitle, onContinue, onStop, card = $bindable() }: {
    nextTitle?: string;
    onContinue: () => void;
    onStop: () => void;
    card?: HTMLElement;
  } = $props();
  let button: HTMLButtonElement;
  // One key press, from a keyboard or a remote control, is enough to go on.
  onMount(() => button.focus());
</script>

<div class="veil">
  <div class="card" bind:this={card} role="alertdialog" aria-labelledby="still-watching-title" aria-describedby={nextTitle ? 'still-watching-next' : undefined}>
    <h2 id="still-watching-title">{$t('still_watching_title')}</h2>
    {#if nextTitle}<p id="still-watching-next">{$t('still_watching_next', { title: nextTitle })}</p>{/if}
    <div class="actions">
      <button bind:this={button} type="button" class="continue" onclick={onContinue}><Icon name="play" size={18} /><span>{$t('still_watching_continue')}</span></button>
      <button type="button" onclick={onStop}>{$t('still_watching_stop')}</button>
    </div>
  </div>
</div>

<style>
  .veil { position: absolute; inset: 0; z-index: 7; display: grid; place-items: center; padding: 20px; background: rgb(0 0 0 / 0.72); font-family: var(--font); }
  .card { width: min(480px, 100%); max-height: 100%; overflow-y: auto; padding: 32px 28px; border-radius: var(--r-lg); background: rgb(17 21 31 / 0.94); box-shadow: 0 20px 60px rgb(0 0 0 / 0.5); color: #f4f6fb; text-align: center; }
  h2 { margin: 0; font-size: 26px; font-weight: 800; line-height: 1.2; letter-spacing: -0.02em; }
  p { margin: 10px 0 0; color: rgb(244 246 251 / 0.7); font-size: 15px; line-height: 1.5; overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; justify-content: center; gap: 12px; margin-top: 24px; }
  button { display: inline-flex; align-items: center; justify-content: center; gap: 8px; min-height: 48px; padding: 0 24px; border: 0; border-radius: var(--r-md); background: rgb(255 255 255 / 0.14); color: #f4f6fb; font: inherit; font-size: 15px; font-weight: 800; cursor: pointer; }
  button:hover { background: rgb(255 255 255 / 0.22); }
  .continue { background: rgb(248 249 252 / 0.95); color: #0b0e18; }
  .continue:hover { background: #fff; }
  .continue :global(svg) { fill: currentColor; }
  button:focus-visible { outline: 3px solid var(--ac); outline-offset: 3px; }
</style>
