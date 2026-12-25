<script lang="ts">
  import type { Snippet } from 'svelte';
  /** A titled block of `SettingRow`s. */
  let { title, note = '', children }: { title: string; note?: string; children: Snippet } = $props();
  const id = $props.id();
</script>

<section class="setting-group" aria-labelledby={id}>
  <h2 {id}>{title}</h2>
  {#if note}<p>{note}</p>{/if}
  <div class="rows">{@render children()}</div>
</section>

<style>
  .setting-group { min-width: 0; margin-bottom: 32px; color: var(--tx); overflow-wrap: anywhere; }
  h2 { margin: 0; padding: 0 4px; font-size: 19px; font-weight: 800; letter-spacing: -0.015em; line-height: 1.3; }
  p { margin: 4px 0 0; padding: 0 4px; max-width: 70ch; color: var(--mu); font-size: 14px; line-height: 1.5; }
  .rows { margin-top: 12px; border: 1px solid var(--line); border-radius: var(--r-lg); background: var(--bg-2); overflow: hidden; }
</style>
