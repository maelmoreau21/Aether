<script lang="ts">
  /** Marks the current title; the bars only move while it plays. */
  let { playing }: { playing: boolean } = $props();
</script>

<span class="equalizer" class:playing aria-hidden="true"><i></i><i></i><i></i></span>

<style>
  .equalizer { display: inline-flex; align-items: flex-end; justify-content: center; gap: 2px; width: 16px; height: 14px; color: var(--ac); }
  i { width: 3px; height: 100%; border-radius: 2px; background: currentColor; transform: scaleY(0.3); transform-origin: bottom; }
  .playing i { animation: bounce 900ms ease-in-out infinite alternate; }
  .playing i:nth-child(1) { animation-delay: -700ms; }
  .playing i:nth-child(2) { animation-delay: -250ms; animation-duration: 700ms; }
  .playing i:nth-child(3) { animation-delay: -500ms; animation-duration: 1100ms; }
  @keyframes bounce { from { transform: scaleY(0.25); } to { transform: scaleY(1); } }
</style>
