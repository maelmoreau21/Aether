<script lang="ts">
  import Icon from '../ui/Icon.svelte';
  import { imagePreviewUrl } from '../catalog/image-url';
  let { src, label, circular = false, eager = false, width = 320 }: { src?: string | null; label: string; circular?: boolean; eager?: boolean; width?: 320 | 640 | 1280 } = $props();
  const url = $derived(src ? imagePreviewUrl(src, width) : null);
  let failed = $state<string | null>(null);
</script>

<span class="artwork" class:circular aria-hidden="true">
  {#if url && failed !== url}<img src={url} alt="" width="400" height="400" loading={eager ? 'eager' : 'lazy'} decoding="async" draggable="false" onerror={() => failed = url} />
  {:else if circular}<span>{label.trim().slice(0, 1).toLocaleUpperCase() || '♪'}</span>
  {:else}<span class="note"><Icon name="music" size={24} /></span>{/if}
</span>

<style>
  .artwork { display: grid; place-items: center; width: 100%; height: 100%; aspect-ratio: 1; overflow: hidden; border-radius: inherit; background: var(--pn-2); color: var(--mu); container-type: size; }
  .circular { border-radius: 50%; corner-shape: round; }
  img { width: 100%; height: 100%; object-fit: cover; }
  .artwork > span { font-size: clamp(16px, 34cqw, 120px); font-weight: 800; letter-spacing: -0.03em; line-height: 1; }
  .note { display: grid; place-items: center; width: 38%; height: 38%; opacity: 0.6; }
  .note :global(svg) { width: 100%; height: 100%; }
</style>
