<script lang="ts">
  import { musicQueue, moveMusic, removeMusic } from './queue';
  import Equalizer from './Equalizer.svelte';
  import Icon from '../ui/Icon.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import { t } from '../i18n';

  /** The current title, then what follows. Titles already played are reached with Previous. */
  const index = $derived($musicQueue.index);
  const upcoming = $derived($musicQueue.tracks.slice(index));
  let dragged = $state<number | null>(null);
  let target = $state<number | null>(null);

  function drop(event: DragEvent) {
    event.preventDefault();
    if (dragged !== null && target !== null) moveMusic(dragged, target);
    dragged = target = null;
  }
</script>

<ol class="queue">
  {#each upcoming as track, offset (`${index + offset}-${track.id}`)}
    {@const at = index + offset}
    {@const current = offset === 0}
    {#if offset === 1}<li class="label" aria-hidden="true">{$t('up_next_label')}</li>{/if}
    <li class="item" class:current class:dragged={dragged === at} class:target={target === at && dragged !== at} draggable={!current}
      ondragstart={event => { dragged = at; if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move'; }}
      ondragover={event => { if (dragged !== null && !current) { event.preventDefault(); target = at; } }}
      ondrop={drop} ondragend={() => dragged = target = null}>
      <button type="button" class="pick" aria-current={current ? 'true' : undefined} aria-label={current ? undefined : $t('play_title', { title: track.title })} onclick={() => musicQueue.update(queue => ({ ...queue, index: at, playing: true }))}>
        <span class="art"><MusicArtwork src={track.coverUrl} label={track.album || track.title} />{#if current}<span class="state"><Equalizer playing={$musicQueue.playing} /></span>{/if}</span>
        <span class="copy"><strong>{track.title}</strong><small>{track.artist || $t('unknown_artist')}</small></span>
      </button>
      {#if !current}
        <span class="tools">
          <button type="button" disabled={offset === 1} onclick={() => moveMusic(at, at - 1)} aria-label={$t('move_up_in_queue', { title: track.title })}><Icon name="chevron-up" size={16} /></button>
          <button type="button" disabled={offset === upcoming.length - 1} onclick={() => moveMusic(at, at + 1)} aria-label={$t('move_down_in_queue', { title: track.title })}><Icon name="chevron-down" size={16} /></button>
          <button type="button" onclick={() => removeMusic(at)} aria-label={$t('remove_from_the_queue', { title: track.title })}><Icon name="close" size={16} /></button>
        </span>
      {/if}
    </li>
  {/each}
</ol>
{#if upcoming.length <= 1}<p>{$t('queue_empty')}</p>{/if}

<style>
  .queue { margin: 0; padding: 0; list-style: none; }
  .label { padding: 20px 8px 8px; font-size: 15px; font-weight: 800; }
  .item { position: relative; display: flex; align-items: center; border-radius: var(--r-sm); }
  .item:hover, .item:focus-within { background: var(--pn); }
  .dragged { opacity: 0.4; }
  .target::before { content: ''; position: absolute; inset: -1px 8px auto; height: 2px; border-radius: 2px; background: var(--ac); }
  button { min-height: 40px; border: 0; background: none; color: inherit; font: inherit; cursor: pointer; }
  .pick { display: flex; flex: 1; align-items: center; gap: 12px; min-width: 0; padding: 6px 8px; border-radius: inherit; text-align: left; }
  .art { position: relative; flex: none; width: 44px; height: 44px; border-radius: var(--r-xs); overflow: hidden; }
  .state { position: absolute; inset: 0; display: grid; place-items: center; background: rgb(6 8 14 / 0.55); }
  .copy { min-width: 0; }
  strong, small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; line-height: 1.4; }
  strong { font-size: 14px; font-weight: 700; }
  small { font-size: 13px; font-weight: 500; color: var(--mu); }
  .tools { display: flex; flex: none; padding-right: 4px; }
  .tools button { display: grid; place-items: center; width: 34px; padding: 0; border-radius: var(--radius-sm); color: var(--mu); }
  .tools button:hover:not(:disabled) { background: var(--pn-2); color: var(--tx); }
  .tools button:disabled { opacity: 0.25; }
  p { margin: 16px 8px; font-size: 14px; line-height: 1.5; color: var(--mu); }
  @media (hover: hover) { .item:not(:hover, :focus-within) .tools { display: none; } }
</style>
