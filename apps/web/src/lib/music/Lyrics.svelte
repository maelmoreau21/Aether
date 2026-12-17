<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { activeLyric, type LyricLine } from './lyrics';
  import { t } from '../i18n';

  /** Lyrics that follow the voice. Reading ahead by hand pauses the following for a moment. */
  let { lines, loading, position, onseek }: { lines: LyricLine[]; loading: boolean; position: () => number; onseek: (time: number) => void } = $props();

  const FOLLOW_AGAIN_MS = 4000;
  /** Lines light up just before they are sung, as the eye needs time to reach them. */
  const LEAD_SECONDS = 0.2;

  let active = $state(-1);
  let reading = $state(false);
  let box = $state<HTMLDivElement>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const synced = $derived(lines.some(line => line.time !== null));

  // The audio element only reports its position four times a second: too late for lyrics.
  onMount(() => {
    let frame = 0;
    const follow = () => { active = synced ? activeLyric(lines, position() + LEAD_SECONDS) : -1; frame = requestAnimationFrame(follow); };
    follow();
    return () => { cancelAnimationFrame(frame); clearTimeout(timer); };
  });

  function centre(smooth: boolean) {
    if (!box) return;
    const line = box.querySelector<HTMLElement>(`[data-line="${active}"]`);
    const top = line ? line.offsetTop - box.clientHeight * 0.36 : 0;
    box.scrollTo({ top, behavior: smooth && !window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'smooth' : 'instant' });
  }
  let shown: LyricLine[] | undefined;
  $effect(() => {
    void active; void box; const current = lines; const following = !reading;
    untrack(() => { if (following) centre(shown === current); shown = current; });
  });

  function read() { if (!synced) return; reading = true; clearTimeout(timer); timer = setTimeout(() => { reading = false; }, FOLLOW_AGAIN_MS); }
  function seek(time: number) { clearTimeout(timer); reading = false; onseek(time); }
</script>

{#if lines.length}
  <div class="lyrics" class:synced class:reading bind:this={box} onwheel={read} ontouchmove={read} role="group" aria-label={$t('lyrics')}>
    {#each lines as line, index (index)}
      {#if line.time === null}<p>{line.text}</p>
      {:else}
        <button type="button" data-line={index} class:active={index === active} class:near={Math.abs(index - active) <= 2} class:pause={!line.text} aria-current={index === active ? 'true' : undefined} onclick={() => seek(line.time!)}>{#if line.text}{line.text}{:else}<span aria-label={$t('instrumental_break')}><i></i><i></i><i></i></span>{/if}</button>
      {/if}
    {/each}
  </div>
{:else}
  <div class="none" role="status">{#if loading}<p>{$t('loading_lyrics')}</p>{:else}<h3>{$t('no_lyrics_title')}</h3><p>{$t('no_lyrics_available_add_a_lrc')}</p>{/if}</div>
{/if}

<style>
  .lyrics { position: relative; height: 100%; overflow-y: auto; overscroll-behavior: contain; scrollbar-width: none; -webkit-mask-image: linear-gradient(transparent, #000 14%, #000 78%, transparent); mask-image: linear-gradient(transparent, #000 14%, #000 78%, transparent); }
  .lyrics::-webkit-scrollbar { display: none; }
  /* Room to bring the first and last lines to the reading height; as padding it would stretch the box. */
  .lyrics::before, .lyrics::after { content: ''; display: block; height: 8vh; }
  .synced::before { height: 20vh; }
  .synced::after { height: 60vh; }
  p { margin: 0; padding: 4px 12px; font-size: clamp(18px, 1.7vw, 26px); font-weight: 600; line-height: 1.55; color: var(--tx); overflow-wrap: anywhere; }
  button { display: block; width: 100%; min-height: 0; margin: 0; padding: 12px; border: 0; border-radius: var(--r-sm); background: none; color: var(--tx); font: inherit; font-size: clamp(24px, 2.7vw, 44px); font-weight: 800; letter-spacing: -0.02em; line-height: 1.22; text-align: left; text-wrap: balance; overflow-wrap: anywhere; cursor: pointer; opacity: 0.28; filter: blur(2px); transform: scale(0.96); transform-origin: left center; transition: opacity 420ms ease, filter 420ms ease, transform 420ms var(--ease), background-color var(--t-fast) ease; }
  button.near { filter: blur(0.6px); }
  button.active { opacity: 1; filter: none; transform: none; }
  /* Pointing at the lyrics or scrolling them means reading: everything is sharp. */
  .lyrics:is(:hover, :focus-within, .reading) button { filter: none; }
  .reading button:not(.active) { opacity: 0.5; }
  button:hover { background: var(--pn); }
  button:not(.active):hover, button:not(.active):focus-visible { opacity: 0.8; }
  button:active:not(:disabled) { filter: none; }
  .pause span { display: inline-flex; gap: 10px; padding: 8px 0; }
  .pause i { width: 12px; height: 12px; border-radius: 50%; corner-shape: round; background: currentColor; }
  .pause.active i { animation: breathe 1.4s ease-in-out infinite alternate; }
  .pause.active i:nth-child(2) { animation-delay: 250ms; }
  .pause.active i:nth-child(3) { animation-delay: 500ms; }
  @keyframes breathe { from { opacity: 0.35; transform: scale(0.8); } to { opacity: 1; transform: scale(1.1); } }
  .none { display: grid; align-content: center; justify-items: center; gap: 8px; height: 100%; padding: 24px; text-align: center; }
  h3 { margin: 0; font-size: 22px; font-weight: 800; letter-spacing: -0.02em; }
  .none p { max-width: 44ch; padding: 0; font-size: 14px; font-weight: 500; color: var(--mu); }
</style>
