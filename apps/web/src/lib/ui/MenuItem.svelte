<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon, { type IconName } from './Icon.svelte';
  import { useMenu } from './menu';

  /** One line of a `Menu`. `checked` makes it a choice; `stay` keeps the menu open once chosen. */
  let { icon, href, onclick, checked, fill = false, danger = false, disabled = false, stay = false, more = false, children }: {
    icon?: IconName; href?: string; onclick?: (event: MouseEvent) => void; checked?: boolean; fill?: boolean;
    danger?: boolean; disabled?: boolean; stay?: boolean; more?: boolean; children: Snippet;
  } = $props();
  const menu = useMenu();

  function choose(event: MouseEvent) {
    if (!stay) menu?.close();
    onclick?.(event);
  }
</script>

{#snippet content()}
  {#if icon}<span class={["icon", { fill }]}><Icon name={icon} size={18} /></span>{/if}
  <span class="text">{@render children()}</span>
  {#if checked}<span class="mark"><Icon name="check" size={18} /></span>{:else if more}<span class="mark quiet"><Icon name="chevron-right" size={16} /></span>{/if}
{/snippet}

{#if href}
  <!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- URL resolved by the caller. -->
  <a class="item" role="menuitem" tabindex="-1" {href} onclick={choose}>{@render content()}</a>
{:else}
  <button type="button" class={["item", { danger }]} role={checked === undefined ? 'menuitem' : 'menuitemradio'} aria-checked={checked} aria-haspopup={more ? 'menu' : undefined} tabindex="-1" {disabled} onclick={choose}>{@render content()}</button>
{/if}

<style>
  .item {
    display: flex; align-items: center; gap: 12px; box-sizing: border-box; width: 100%; min-height: 42px; padding: 6px 12px;
    border: 0; border-radius: var(--radius-sm); background: none; color: var(--tx);
    font: inherit; font-size: 14px; font-weight: 600; text-align: left; text-decoration: none; cursor: pointer;
  }
  .icon { display: grid; flex: none; color: var(--mu); }
  .icon.fill { color: var(--ac); }
  .icon.fill :global(svg) { fill: currentColor; }
  .text { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .mark { display: grid; flex: none; color: var(--ac); }
  .mark.quiet { color: var(--mu); }
  .item:hover:not(:disabled), .item:focus-visible { background: var(--pn-2); }
  .item:focus { outline: none; }
  .item:disabled { opacity: 0.4; }
  .item:focus-visible { outline: 2px solid var(--ac); outline-offset: -2px; }
  .danger, .danger .icon { color: var(--err); }
  .danger:hover:not(:disabled), .danger:focus-visible { background: var(--err-soft); }
  @media (max-width: 760px) { .item { min-height: 50px; gap: 14px; font-size: 16px; } }
</style>
