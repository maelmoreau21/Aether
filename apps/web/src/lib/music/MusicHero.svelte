<script lang="ts">
  import type { Snippet } from 'svelte';
  import { playMusic, shuffleTracks, type MusicTrack } from './queue';
  import { imagePreviewUrl } from '../catalog/image-url';
  import { session } from '../auth/session';
  import Icon from '../ui/Icon.svelte';
  import { editor, type EditTarget } from './editor.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import { t } from '../i18n';

  /** Top of an album or artist page, tinted by its cover. */
  let { title, cover, ambient = cover, circular = false, tracks, subtitle, details, target }: {
    title: string; cover: string | null | undefined; /** Colours the page when there is no picture. */ ambient?: string | null; circular?: boolean; tracks: MusicTrack[]; subtitle?: Snippet; details: string;
    /** What the administrator corrects from here. */ target: EditTarget;
  } = $props();
</script>

{#if ambient}{#key ambient}<div class="ambient" aria-hidden="true"><img src={imagePreviewUrl(ambient, 320)} alt="" /></div>{/key}{/if}
<header class="hero">
  <div class="cover" class:circular><MusicArtwork src={cover} label={title} {circular} width={640} /></div>
  <div class="copy">
    <h1>{title}</h1>
    {#if subtitle}<p class="subtitle">{@render subtitle()}</p>{/if}
    <p class="details">{details}</p>
    <div class="actions">
      <button type="button" class="primary" disabled={!tracks.length} onclick={() => playMusic(tracks)}><Icon name="play" size={18} />{$t('play_all')}</button>
      <button type="button" disabled={!tracks.length} onclick={() => shuffleTracks(tracks)}><Icon name="shuffle" size={18} />{$t('shuffle_all')}</button>
      {#if $session?.user.role === 'administrator'}<button type="button" class="edit" onclick={() => editor.target = target} aria-label={$t('edit_music_information')} title={$t('edit_music_information')}><Icon name="edit" size={18} /></button>{/if}
    </div>
  </div>
</header>

<style>
  /* Starts behind the transparent site header. */
  .ambient { position: absolute; inset: calc(-73px * var(--ui-scale, 1)) 0 auto; z-index: -1; height: min(620px, 80vh); overflow: hidden; pointer-events: none; opacity: calc(var(--ambient-opacity) * 1.6); -webkit-mask-image: linear-gradient(#000 20%, transparent); mask-image: linear-gradient(#000 20%, transparent); }
  .ambient img { width: 100%; height: 100%; object-fit: cover; filter: blur(80px) saturate(1.5); transform: scale(1.3); animation: appear var(--t-slow) ease; }
  @keyframes appear { from { opacity: 0; } }
  .hero { display: flex; align-items: flex-end; gap: 36px; margin-bottom: 36px; }
  .cover { flex: none; width: clamp(200px, 20vw, 300px); aspect-ratio: 1; border-radius: var(--r-md); box-shadow: 0 24px 60px var(--shadow-c); }
  .circular { border-radius: 50%; corner-shape: round; }
  .copy { min-width: 0; }
  h1 { margin: 0; font-size: clamp(28px, 3.6vw, 52px); font-weight: 800; letter-spacing: -0.03em; line-height: 1.08; text-wrap: balance; overflow-wrap: anywhere; }
  .subtitle { margin: 8px 0 0; font-size: clamp(18px, 1.6vw, 24px); font-weight: 700; color: var(--ac); }
  .subtitle :global(a:hover) { color: var(--ac); }
  .details { margin: 8px 0 0; font-size: 14px; font-weight: 600; color: var(--mu); }
  .actions { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 22px; }
  .actions button { display: inline-flex; align-items: center; justify-content: center; gap: 10px; min-width: 136px; min-height: 46px; padding: 0 22px; border: 0; border-radius: var(--r-md); background: var(--pn-2); color: var(--tx); font: inherit; font-size: 15px; font-weight: 700; cursor: pointer; }
  .actions button:hover:not(:disabled) { background: var(--pn-3); }
  .actions .primary, .actions .primary:hover:not(:disabled) { background: var(--btn); color: var(--btn-tx); }
  .actions .edit { flex: none; min-width: 46px; padding: 0; }
  .primary :global(svg) { fill: currentColor; }
  @media (max-width: 700px) {
    .hero { flex-direction: column; align-items: center; gap: 20px; margin-bottom: 24px; text-align: center; }
    .cover { width: min(62vw, 260px); }
    .copy { width: 100%; }
    .actions button { flex: 1; min-width: 0; }
  }
</style>
