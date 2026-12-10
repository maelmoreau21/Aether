<script lang="ts">
  import {onMount} from 'svelte';
  import {get} from 'svelte/store';
  import {musicQueue,nextMusic,removeMusic,moveMusic,shuffleMusic,clearMusic} from './queue';
  import {parseLyrics,type LyricLine} from './lyrics';
  import {onSessionGenerationChange} from '../auth/session';
  import {PlaybackCollector} from '../statistics/collector';
  import {imagePreviewUrl} from '../catalog/image-url';
  import Icon from '../ui/Icon.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import ReportButton from '../applications/ReportButton.svelte';
  import { t } from '../i18n';
  const VOLUME_KEY='aether.music.volume';
  function loadVolume(){if(typeof localStorage==='undefined')return 1;const stored=localStorage.getItem(VOLUME_KEY);if(stored===null||stored==='')return 1;const raw=Number(stored);return Number.isFinite(raw)&&raw>=0&&raw<=1?raw:1;}
  function setVolume(next:number){volume=Math.max(0,Math.min(1,next));if(audio)audio.volume=volume;if(typeof localStorage!=='undefined'){try{localStorage.setItem(VOLUME_KEY,String(volume));}catch{/* Ignore storage errors. */}}}
  function cycleRepeat(){musicQueue.update(q=>({...q,repeat:q.repeat==='off'?'all':q.repeat==='all'?'one':'off'}));}
  let audio:HTMLAudioElement;let position=$state(0);let duration=$state(0);let paused=$state(true);let error=$state('');let panel=$state<'queue'|'lyrics'|null>(null);let lyrics=$state<LyricLine[]>([]);let lyricsLoading=$state(false);let volume=$state(loadVolume());
  const current=$derived($musicQueue.tracks[$musicQueue.index]);
  let collector:PlaybackCollector|undefined;
  function beginStatistics(track=current){
    collector?.stop();
    collector=track?new PlaybackCollector(audio,{mediaId:track.id,music:true,info:()=>({method:'direct',audio:{id:track.id,language:'und',codec:track.codec}})}):undefined;
  }
  function musicSeek(value:number){const from=audio.currentTime;audio.currentTime=value;collector?.seek(value,from);position=audio.currentTime;}
  function musicEnded(){
    collector?.stop(true);collector=undefined;
    if($musicQueue.repeat==='one'||($musicQueue.repeat==='all'&&$musicQueue.tracks.length===1)){audio.currentTime=0;beginStatistics();void audio.play().catch(()=>{error=$t('unable_to_resume_the_title');musicQueue.update(q=>({...q,playing:false}));});}
    else nextMusic(true);
  }
  function skipMusic(){collector?.stop(false,'next');collector=undefined;nextMusic();}
  let panelDialog=$state<HTMLDialogElement>();
  let playerElement=$state<HTMLElement>();
  $effect(()=>{if(!current){panel=null;return;}if(panel)panelDialog?.showModal();else panelDialog?.close();});
  $effect(()=>{const node=playerElement;if(!node)return;const observer=new ResizeObserver(()=>document.documentElement.style.setProperty('--music-player-height',`${node.getBoundingClientRect().height}px`));observer.observe(node);return()=>{observer.disconnect();document.documentElement.style.removeProperty('--music-player-height');};});
  const activeLine=$derived(lyrics.findLastIndex((line,i)=>line.time!==null&&line.time<=position&&(lyrics[i+1]?.time??Infinity)>position));
  let lyricsBox=$state<HTMLDivElement>();
  $effect(()=>{const line=activeLine;if(panel==='lyrics'&&line>=0)lyricsBox?.querySelector(`[data-line="${line}"]`)?.scrollIntoView({block:'nearest',behavior:window.matchMedia('(prefers-reduced-motion: reduce)').matches?'auto':'smooth'});});
  function time(value:number){return Number.isFinite(value)?`${Math.floor(value/60)}:${String(Math.floor(value%60)).padStart(2,'0')}`:'0:00';}
  function toggle(){musicQueue.update(q=>({...q,playing:!q.playing}));}
  function previous(){if(audio.currentTime>3){musicSeek(0);return;}collector?.stop(false,'previous');collector=undefined;musicQueue.update(q=>({...q,index:Math.max(0,q.index-1),playing:true}));}
  onMount(()=>{
    let loaded='';let epoch=0;let pending:AbortController|undefined;let starting=false;let priorTracks:unknown;let priorIndex=-1;
    const preloadAudio = typeof Audio !== 'undefined' ? new Audio() : undefined;
    if (preloadAudio) { preloadAudio.preload = 'auto'; preloadAudio.muted = true; }
    const unsubscribe=musicQueue.subscribe(q=>{
      const track=q.tracks[q.index];
      document.body.classList.toggle('music-playing',!!track);
      if(!track){collector?.stop();collector=undefined;epoch++;loaded='';pending?.abort();audio.pause();audio.removeAttribute('src');audio.load();if(preloadAudio){preloadAudio.removeAttribute('src');preloadAudio.load();}lyrics=[];return;}
      const changed=track.id!==loaded||(q.tracks===priorTracks&&q.index!==priorIndex);
      priorTracks=q.tracks;priorIndex=q.index;
      if(changed){
        beginStatistics(track);
        const generation=++epoch;loaded=track.id;error='';position=0;duration=track.duration??0;lyrics=[];
        pending?.abort();const controller=new AbortController();pending=controller;lyricsLoading=true;
        const timeout=setTimeout(()=>controller.abort(),8000);
        void fetch(`/api/v1/music/tracks/${encodeURIComponent(track.id)}/lyrics`,{signal:controller.signal,cache:'no-store'}).then(async response=>{
          if(!response.ok)throw new Error();const data=await response.json();if(epoch===generation)lyrics=parseLyrics(data.text);
        }).catch(()=>{}).finally(()=>{clearTimeout(timeout);if(epoch===generation)lyricsLoading=false;});
        audio.src=`/api/v1/music/tracks/${encodeURIComponent(track.id)}/content`;audio.volume=volume;audio.load();
        const upcoming=q.tracks[q.index+1]??(q.repeat==='all'&&q.tracks.length>1?q.tracks[0]:undefined);
        if(preloadAudio){if(upcoming){preloadAudio.src=`/api/v1/music/tracks/${encodeURIComponent(upcoming.id)}/content`;preloadAudio.load();}else{preloadAudio.removeAttribute('src');preloadAudio.load();}}
        if('mediaSession' in navigator){const artwork=track.coverUrl?[{src:imagePreviewUrl(track.coverUrl,640)}]:[];navigator.mediaSession.metadata=new MediaMetadata({title:track.title,artist:track.artist,album:track.album,artwork});}
      }
      if(q.playing&&audio.ended&&!collector)beginStatistics(track);
      if(q.playing&&audio.paused&&!starting){const generation=epoch;starting=true;void audio.play().catch(()=>{if(epoch===generation){error=$t('playback_unavailable_check_the_format_the');musicQueue.update(q=>({...q,playing:false}));}}).finally(()=>{starting=false;if(epoch!==generation&&get(musicQueue).playing){void audio.play().catch(()=>{});}});}
      else if(!q.playing)audio.pause();
    });
    const logout=onSessionGenerationChange(()=>clearMusic());
    const videoPlay=(event:Event)=>{if(event.target instanceof HTMLVideoElement)musicQueue.update(q=>({...q,playing:false}));};
    document.addEventListener('play',videoPlay,true);
    if('mediaSession' in navigator){for(const [action,handler] of Object.entries({play:()=>musicQueue.update(q=>({...q,playing:true})),pause:()=>musicQueue.update(q=>({...q,playing:false})),nexttrack:skipMusic,previoustrack:previous,seekto:(details:MediaSessionActionDetails)=>{if(details.seekTime!==undefined)musicSeek(details.seekTime);}})){try{navigator.mediaSession.setActionHandler(action as MediaSessionAction,handler);}catch{/* Optional platform controls. */}}}
    return()=>{collector?.stop();unsubscribe();logout();pending?.abort();epoch++;audio.pause();audio.removeAttribute('src');audio.load();if(preloadAudio){preloadAudio.removeAttribute('src');preloadAudio.load();}document.body.classList.remove('music-playing');document.removeEventListener('play',videoPlay,true);if('mediaSession' in navigator){navigator.mediaSession.metadata=null;for(const action of ['play','pause','nexttrack','previoustrack','seekto'] as MediaSessionAction[])navigator.mediaSession.setActionHandler(action,null);}};
  });
</script>
<audio bind:this={audio} ontimeupdate={()=>position=audio.currentTime} ondurationchange={()=>duration=Number.isFinite(audio.duration)?audio.duration:0} onplay={()=>{if(!$musicQueue.playing){audio.pause();return;}paused=false;document.querySelectorAll('video').forEach(video=>video.pause());}} onpause={()=>paused=true} onended={musicEnded} onerror={()=>{if(current){error=$t('playback_unavailable_undecodable_format');musicQueue.update(q=>({...q,playing:false}));}}}></audio>
{#snippet controls()}
  <div class="buttons"><button onclick={previous} aria-label={$t('previous_track')}><Icon name="chapter-prev" size={20} /></button><button class="play" onclick={toggle} aria-label={paused?$t('play_the_music'):$t('pause_the_music')}><Icon name={paused?'play':'pause'} size={20} /></button><button onclick={skipMusic} aria-label={$t('next_track')}><Icon name="chapter-next" size={20} /></button></div>
  <label class="timeline"><span>{time(position)}</span><input aria-label={$t('position_in_the_track')} aria-valuetext={`${time(position)} sur ${time(duration)}`} type="range" min="0" max={duration||1} step="0.1" value={position} oninput={event=>musicSeek(Number(event.currentTarget.value))} /><span>{time(duration)}</span></label>
{/snippet}
{#if current}
  <section class="music-player" aria-label={$t('music_player')} bind:this={playerElement}>
    <div class="bar"><button class="now" aria-label={$t('up_next', { count: $musicQueue.tracks.length })} aria-haspopup="dialog" onclick={()=>panel='queue'}><span class="art"><MusicArtwork src={current.coverUrl} label={current.album||current.title} /></span><span class="now-copy"><strong>{current.title}</strong><small>{$t('up_next_label')} · {current.artist||$t('unknown_artist')}</small></span></button>
      <div class="transport">{@render controls()}</div>
      <div class="extras"><ReportButton variant="bar" trackId={current.id} title={current.title} positionSeconds={position} context={{ engine: 'direct' }} /><button onclick={shuffleMusic} aria-label={$t('shuffle_the_queue')} title={$t('shuffle_the_queue')}><Icon name="shuffle" size={18} /></button><button class="repeat-btn" class:active={$musicQueue.repeat!=='off'} onclick={cycleRepeat} aria-label={$t('music_repeat')} title={$musicQueue.repeat==='one'?$t('this_track'):$t('music_repeat')}><Icon name="repeat" size={18} />{#if $musicQueue.repeat==='one'}<span class="repeat-one">1</span>{/if}</button><button aria-haspopup="dialog" onclick={()=>panel='lyrics'}>{$t('lyrics')}</button><label class="volume"><Icon name="volume" size={18} /><input aria-label={$t('music_volume')} type="range" min="0" max="1" step="0.01" value={volume} oninput={event=>setVolume(Number(event.currentTarget.value))} /></label><button onclick={clearMusic} aria-label={$t('stop_and_clear_the_queue')}><Icon name="close" size={20} /></button></div>
    </div>
    {#if error}<p class="playback-error" role="alert">{error}</p>{/if}
    <dialog class="music-dialog" bind:this={panelDialog} aria-labelledby="music-panel-title" oncancel={()=>panel=null} onclose={()=>panel=null}>
      <header class="panel-heading"><div><h2 id="music-panel-title">{$t('now_playing')}</h2><p>{current.title}</p></div><button onclick={()=>panel=null} aria-label={$t('close_the_music_panel')}><Icon name="close" size={20} /></button></header>
      <div class="panel-tabs" role="group" aria-label={$t('music_panel')}><button aria-pressed={panel==='queue'} onclick={()=>panel='queue'}>{$t('up_next', { count: $musicQueue.tracks.length })}</button><button aria-pressed={panel==='lyrics'} onclick={()=>panel='lyrics'}>{$t('lyrics')}</button></div>
      <div class="panel-body">
        {#if panel==='queue'}<ol>{#each $musicQueue.tracks as track,i (`${i}-${track.id}`)}<li class:current={i===$musicQueue.index}><button class="queue-title" aria-current={i===$musicQueue.index?'true':undefined} onclick={()=>musicQueue.update(q=>({...q,index:i,playing:true}))}><strong>{track.title}</strong><small>{track.artist}</small></button><button class="queue-move" disabled={i===0} onclick={()=>moveMusic(i,i-1)} aria-label={$t('move_up_in_queue', { title: track.title })}><Icon name="chevron-up" size={16} /></button><button class="queue-move" disabled={i===$musicQueue.tracks.length-1} onclick={()=>moveMusic(i,i+1)} aria-label={$t('move_down_in_queue', { title: track.title })}><Icon name="chevron-down" size={16} /></button><button onclick={()=>removeMusic(i)} aria-label={$t('remove_from_the_queue', { title: track.title })}><Icon name="close" size={18} /></button></li>{/each}</ol>
        {:else if lyricsLoading}<p role="status">{$t('loading_lyrics')}</p>{:else if lyrics.length}<div class="lyrics" bind:this={lyricsBox}>{#each lyrics as line,i (i)}<p data-line={i} class:active={i===activeLine}>{#if line.time!==null}<button onclick={()=>audio.currentTime=line.time!}>{line.text||'♪'}</button>{:else}{line.text}{/if}</p>{/each}</div>{:else}<p>{$t('no_lyrics_available_add_a_lrc')}</p>{/if}
        <details class="playback-settings"><summary>{$t('playback_options')}</summary><div><button onclick={shuffleMusic}>{$t('shuffle_the_queue')}</button><label>{$t('music_repeat')}<select aria-label={$t('music_repeat')} value={$musicQueue.repeat} onchange={event=>musicQueue.update(q=>({...q,repeat:event.currentTarget.value as 'off'|'all'|'one'}))}><option value="off">{$t('disabled_state')}</option><option value="all">{$t('whole_queue')}</option><option value="one">{$t('this_track')}</option></select></label><label>{$t('volume')}<input aria-label={$t('panel_music_volume')} type="range" min="0" max="1" step="0.01" value={volume} oninput={event=>setVolume(Number(event.currentTarget.value))} /></label><button onclick={()=>{panel=null;clearMusic();}}>{$t('stop_and_clear_the_queue')}</button></div></details>
      </div>
      <div class="panel-transport">{@render controls()}{#if error}<p class="playback-error" role="alert">{error}</p>{/if}</div>
    </dialog>
  </section>
{/if}
<style>
  :global(body.music-playing) { padding-bottom: calc(var(--music-player-height, 110px) + 24px); }
  :global(body:has(.music-dialog[open])) { overflow: hidden; }
  /* Lecteur persistant : une barre translucide, une seule instance dans le layout */
  .music-player { position: fixed; bottom: 0; padding-bottom: env(safe-area-inset-bottom, 0px); left: 0; right: 0; z-index: 120; background: var(--glass); backdrop-filter: blur(18px); -webkit-backdrop-filter: blur(18px); border-top: 1px solid var(--line); color: var(--tx); }
  .bar { display: grid; grid-template-columns: minmax(0, 1fr) minmax(280px, 1.4fr) minmax(0, 1fr); gap: 24px; max-width: var(--maxw); margin: 0 auto; padding: 10px var(--gutter); align-items: center; }
  button, select { font: inherit; color: inherit; min-height: 44px; border: 0; background: transparent; border-radius: 14px; padding: 0 12px; cursor: pointer; font-weight: 700; transition: background-color var(--t-fast) ease; }
  button:hover { background: var(--pn-2); }
  button { display: inline-flex; align-items: center; justify-content: center; }
  .now { display: flex; gap: 12px; min-width: 0; padding: 0; text-align: left; justify-content: start; }
  .now:hover { background: none; }
  .now-copy { min-width: 0; }
  .now strong, .now small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .now strong { font-size: 14px; font-weight: 800; }
  small { color: var(--mu); margin-top: 2px; font-size: 12px; font-weight: 500; }
  .art { display: block; width: 52px; height: 52px; flex: none; border-radius: 12px; overflow: hidden; }
  .buttons, .extras, .timeline { display: flex; align-items: center; justify-content: center; gap: 6px; min-width: 0; }
  .buttons button { width: 44px; padding: 0; }
  .buttons .play, .buttons .play:hover { width: 48px; height: 48px; background: var(--btn); color: var(--btn-tx); border-radius: 16px; }
  .timeline { font-size: 12px; font-weight: 600; font-variant-numeric: tabular-nums; color: var(--mu); margin-top: 4px; }
  .timeline input { flex: 1; min-width: 0; width: 100%; height: 24px; margin: 0; }
  input { accent-color: var(--ac); }
  .extras { justify-content: end; font-size: 13px; }
  .extras > button:last-child { width: 44px; padding: 0; }
  .volume { display: flex; gap: 8px; align-items: center; color: var(--mu); }
  .volume input { width: 80px; }
  .playback-error { margin: 0; padding: 10px var(--gutter); background: var(--err-soft); color: var(--err); font-size: 13px; font-weight: 600; line-height: 1.5; overflow-wrap: anywhere; }
  .music-dialog { width: min(720px, calc(100vw - 48px)); height: min(740px, calc(100dvh - 48px)); max-height: calc(100dvh - 48px); max-width: none; padding: 0; overflow: hidden; border: 1px solid var(--line); border-radius: var(--r-xl); background: var(--bg-3); color: var(--tx); box-shadow: var(--shadow); }
  .music-dialog[open] { display: flex; flex-direction: column; }
  .music-dialog::backdrop { background: rgb(6 8 14 / 0.55); backdrop-filter: blur(4px); }
  /* Halo : sur ordinateur, file d'attente et paroles dans un panneau latéral au-dessus du lecteur */
  @media (min-width: 901px) {
    .music-dialog { position: fixed; inset: 16px 16px calc(var(--music-player-height, 110px) + 16px) auto; width: 420px; height: auto; max-height: none; margin: 0; }
    .music-dialog::backdrop { background: rgb(6 8 14 / 0.25); backdrop-filter: none; }
  }
  .panel-heading { display: flex; align-items: center; justify-content: space-between; gap: 16px; padding: 20px 24px; flex: none; }
  .panel-heading > div { min-width: 0; }
  .panel-heading > button { width: 44px; flex: none; padding: 0; background: var(--pn); }
  h2 { font-size: 24px; font-weight: 800; letter-spacing: -0.02em; margin: 0; }
  .panel-heading p { margin: 4px 0 0; color: var(--mu); font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .panel-tabs { display: inline-flex; gap: 4px; margin: 0 24px 8px; padding: 4px; border-radius: var(--r-pill); background: var(--pn); flex: none; align-self: flex-start; }
  .panel-tabs button { min-height: 36px; padding: 0 16px; border-radius: var(--r-pill); color: var(--mu); font-size: 14px; }
  .panel-tabs button:hover { background: none; color: var(--tx); }
  .panel-tabs [aria-pressed=true], .panel-tabs [aria-pressed=true]:hover { background: var(--tx); color: var(--bg); }
  .panel-body { overflow: auto; overscroll-behavior: contain; min-height: 0; padding: 8px 24px 24px; flex: 1; }
  .panel-body > p { font-size: 14px; line-height: 1.7; color: var(--mu); }
  ol { padding: 0; margin: 0; list-style: none; }
  li { display: flex; align-items: center; gap: 8px; padding: 2px 0; min-width: 0; }
  li > button:last-child, .queue-move { flex: none; width: 44px; padding: 0; color: var(--mu); }
  .queue-move:disabled { opacity: 0.3; cursor: default; }
  .repeat-btn { position: relative; color: var(--mu); }
  .repeat-btn.active { color: var(--ac); }
  .repeat-one { position: absolute; font-size: 9px; font-weight: 800; bottom: 8px; right: 6px; line-height: 1; }
  .queue-title { display: block; flex: 1; min-width: 0; text-align: left; padding: 8px 12px; }
  .queue-title strong, .queue-title small { display: block; overflow-wrap: anywhere; font-size: 14px; line-height: 1.4; }
  .queue-title small { font-size: 12px; }
  .current .queue-title { background: var(--ac-soft); }
  .current .queue-title strong { color: var(--ac); }
  .lyrics { font-size: clamp(20px, 3vw, 26px); font-weight: 700; line-height: 1.6; white-space: pre-wrap; overflow-wrap: anywhere; }
  .lyrics p { margin: 0; color: var(--mu-2); transition: color var(--t-med) ease; }
  .lyrics p.active { color: var(--tx); }
  .lyrics button { font: inherit; line-height: inherit; text-align: left; justify-content: start; width: 100%; padding: 6px 0; }
  .lyrics button:hover { background: none; color: var(--tx); }
  .playback-settings { margin-top: 24px; border-top: 1px solid var(--line); }
  summary { min-height: 48px; padding-block: 14px; font-size: 14px; font-weight: 700; cursor: pointer; }
  .playback-settings > div { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; padding: 12px 0; }
  .playback-settings > div > button { background: var(--pn); }
  .playback-settings label { display: grid; gap: 8px; font-size: 14px; font-weight: 700; }
  select { min-width: 0; width: 100%; font-size: 15px; background-color: var(--pn); }
  .playback-settings input { width: 100%; min-width: 0; min-height: 44px; }
  .panel-transport { padding: 12px 24px; border-top: 1px solid var(--line); flex: none; }
  .panel-transport .playback-error { margin-top: 12px; }
  @media (max-width: 900px) {
    .bar { grid-template-columns: minmax(0, 1fr) auto; gap: 4px 12px; padding: 8px 16px; }
    .transport { display: contents; }
    .transport .buttons { grid-column: 2; grid-row: 1; gap: 0; }
    .transport .timeline { grid-column: 1 / -1; grid-row: 2; margin: 0; }
    .timeline input { height: 32px; }
    .extras { display: none; }
    .art { width: 44px; height: 44px; }
    .now { gap: 10px; }
  }
  @media (max-width: 600px) {
    .music-dialog { width: 100vw; height: 100dvh; max-height: 100dvh; margin: 0; border: 0; border-radius: 0; }
    .panel-heading { padding: 16px; }
    .panel-tabs { margin-inline: 16px; }
    .panel-body { padding-inline: 16px; }
    .panel-transport { padding: 12px 16px calc(12px + env(safe-area-inset-bottom, 0px)); }
    .playback-settings > div { grid-template-columns: minmax(0, 1fr); }
  }
  @media (max-height: 520px) {
    .panel-heading { padding: 8px 16px; }
    .panel-heading p { display: none; }
    .music-dialog { height: 100dvh; max-height: 100dvh; margin: auto; }
    .panel-transport { padding: 8px 16px; }
  }
</style>
