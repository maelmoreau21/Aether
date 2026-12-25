<script lang="ts">
  import {onMount} from 'svelte';
  import {get} from 'svelte/store';
  import {musicQueue,nextMusic,toggleShuffle,clearMusic,soundUrl} from './queue';
  import {parseLyrics,type LyricLine} from './lyrics';
  import {clock} from './links';
  import {correctTrack,trackDetail} from './library.svelte';
  import {editor} from './editor.svelte';
  import {onSessionGenerationChange} from '../auth/session';
  import {PlaybackCollector} from '../statistics/collector';
  import {imagePreviewUrl} from '../catalog/image-url';
  import {ownMusicSession,setHandlers,whenMusicOwns} from '../player/media-session';
  import Icon from '../ui/Icon.svelte';
  import FavoriteButton from './FavoriteButton.svelte';
  import MusicArtwork from './MusicArtwork.svelte';
  import MusicLinks from './MusicLinks.svelte';
  import MusicQueue from './MusicQueue.svelte';
  import MusicRange from './MusicRange.svelte';
  import NowPlaying,{type Pane} from './NowPlaying.svelte';
  import { t, type TranslationKey } from '../i18n';

  /** Global music player. `suspended` pages (administration) have no player: the music pauses and the queue is kept. */
  let {suspended=false}:{suspended?:boolean}=$props();

  const VOLUME_KEY='aether.music.volume';
  const PANE_KEY='aether.music.pane';
  function loadVolume(){if(typeof localStorage==='undefined')return 1;try{const stored=localStorage.getItem(VOLUME_KEY);if(stored===null||stored==='')return 1;const raw=Number(stored);return Number.isFinite(raw)&&raw>=0&&raw<=1?raw:1;}catch{return 1;}}
  function setVolume(next:number){volume=Math.max(0,Math.min(1,next));if(audio)audio.volume=volume;if(volume>0)audible=volume;if(typeof localStorage!=='undefined'){try{localStorage.setItem(VOLUME_KEY,String(volume));}catch{/* Ignore storage errors. */}}}
  function cycleRepeat(){musicQueue.update(q=>({...q,repeat:q.repeat==='off'?'all':q.repeat==='all'?'one':'off'}));}
  let audio:HTMLAudioElement;let position=$state(0);let duration=$state(0);let paused=$state(true);let error=$state('');let lyrics=$state<LyricLine[]>([]);let lyricsLoading=$state(false);let volume=$state(loadVolume());
  let retryCount=0;let retryTimer:ReturnType<typeof setTimeout>|undefined;
  function clearRetry(){if(retryTimer!==undefined){clearTimeout(retryTimer);retryTimer=undefined;}}
  /** Why a title does not play: an online one depends on its service, not on a file. */
  const unplayable=(otherwise:TranslationKey)=>current?.online?$t('online_playback_unavailable',{service:current.online.service}):$t(otherwise);
  function handleAudioError(){
    if(!current)return;
    if($musicQueue.playing&&retryCount<2){
      const trackId=current.id;const resumeAt=Number.isFinite(audio.currentTime)&&audio.currentTime>0?audio.currentTime:position;
      const delay=retryCount===0?800:2000;retryCount++;clearRetry();
      retryTimer=setTimeout(()=>{
        retryTimer=undefined;
        if(!current||current.id!==trackId||!$musicQueue.playing)return;
        audio.src=soundUrl(current);audio.load();
        if(resumeAt>0)audio.addEventListener('loadedmetadata',()=>{try{audio.currentTime=Math.min(resumeAt,Number.isFinite(audio.duration)?audio.duration:resumeAt);}catch{/* ignore */}},{once:true});
        void audio.play().catch(()=>{error=unplayable('playback_unavailable_undecodable_format');musicQueue.update(q=>({...q,playing:false}));});
      },delay);
      return;
    }
    error=unplayable('playback_unavailable_undecodable_format');musicQueue.update(q=>({...q,playing:false}));
  }
  let audible=1;
  /** Position under the finger while the timeline is dragged; the sound only jumps on release. */
  let scrub=$state<number|null>(null);
  let queueOpen=$state(false);
  let fullScreen=$state(false);
  let pane=$state<Pane>('cover');
  const current=$derived($musicQueue.tracks[$musicQueue.index]);
  const visible=$derived(Boolean(current)&&!suspended);
  const shownPosition=$derived(scrub??position);
  let collector:PlaybackCollector|undefined;
  function beginStatistics(track=current){
    collector?.stop();
    // Statistics describe the library: an online title is not part of it.
    collector=track&&!track.online?new PlaybackCollector(audio,{mediaId:track.id,music:true,info:()=>({method:'direct',audio:{id:track.id,language:'und',codec:track.codec}})}):undefined;
  }
  function musicSeek(value:number){if(!Number.isFinite(value))return;const limit=Number.isFinite(audio.duration)?audio.duration:Math.max(0,value);const clamped=Math.max(0,Math.min(limit,value));const from=audio.currentTime;audio.currentTime=clamped;collector?.seek(clamped,from);position=audio.currentTime;}
  function lyricsSeek(value:number){musicSeek(value);musicQueue.update(q=>({...q,playing:true}));}
  function musicEnded(){
    collector?.stop(true);collector=undefined;
    if($musicQueue.repeat==='one'||($musicQueue.repeat==='all'&&$musicQueue.tracks.length===1)){audio.currentTime=0;beginStatistics();void audio.play().catch(()=>{error=$t('unable_to_resume_the_title');musicQueue.update(q=>({...q,playing:false}));});}
    else nextMusic(true);
  }
  function skipMusic(){collector?.stop(false,'next');collector=undefined;nextMusic();}
  function openFullScreen(next?:Pane){
    if(next)pane=next;
    else{let stored:string|null=null;if(typeof localStorage!=='undefined'){try{stored=localStorage.getItem(PANE_KEY);}catch{/* Ignore storage errors. */}}pane=stored==='lyrics'||stored==='queue'?stored:'cover';}
    queueOpen=false;fullScreen=true;
  }
  function closeFullScreen(){fullScreen=false;try{localStorage.setItem(PANE_KEY,pane);}catch{/* Ignore storage errors. */}}
  let playerElement=$state<HTMLElement>();
  $effect(()=>{if(!visible){queueOpen=false;fullScreen=false;}document.body.classList.toggle('music-playing',visible);return()=>document.body.classList.remove('music-playing');});
  $effect(()=>{if(suspended)musicQueue.update(q=>q.playing?{...q,playing:false}:q);});
  $effect(()=>{const node=playerElement;if(!node)return;const observer=new ResizeObserver(()=>document.documentElement.style.setProperty('--music-player-height',`${node.getBoundingClientRect().height}px`));observer.observe(node);return()=>{observer.disconnect();document.documentElement.style.removeProperty('--music-player-height');};});
  function describeTrack(){const {tracks,index}=get(musicQueue);const track=tracks[index];if(!track||!('mediaSession' in navigator))return;const artwork=track.coverUrl?[{src:imagePreviewUrl(track.coverUrl,640)}]:[];navigator.mediaSession.metadata=new MediaMetadata({title:track.title,artist:track.artist,album:track.album,artwork});}
  function toggle(){musicQueue.update(q=>({...q,playing:!q.playing}));}
  function previous(){if(audio.currentTime>3||$musicQueue.index===0){musicSeek(0);return;}collector?.stop(false,'previous');collector=undefined;musicQueue.update(q=>({...q,index:Math.max(0,q.index-1),playing:true}));}
  onMount(()=>{
    let loaded='';let epoch=0;let pending:AbortController|undefined;let starting=false;let priorTracks:unknown;let priorIndex=-1;
    const preloadAudio = typeof Audio !== 'undefined' ? new Audio() : undefined;
    if (preloadAudio) { preloadAudio.preload = 'auto'; preloadAudio.muted = true; }
    const unsubscribe=musicQueue.subscribe(q=>{
      const track=q.tracks[q.index];
      if(!track){collector?.stop();collector=undefined;epoch++;loaded='';pending?.abort();audio.pause();audio.removeAttribute('src');audio.load();if(preloadAudio){preloadAudio.removeAttribute('src');preloadAudio.load();}lyrics=[];return;}
      const changed=track.id!==loaded||(q.tracks===priorTracks&&q.index!==priorIndex);
      priorTracks=q.tracks;priorIndex=q.index;
      if(changed){
        clearRetry();retryCount=0;
        beginStatistics(track);
        const generation=++epoch;loaded=track.id;error='';position=0;duration=track.duration??0;lyrics=[];
        pending?.abort();const controller=new AbortController();pending=controller;lyricsLoading=!track.online;
        const timeout=setTimeout(()=>controller.abort(),8000);
        if(track.online)clearTimeout(timeout);
        else void fetch(`/api/v1/music/tracks/${encodeURIComponent(track.id)}/lyrics`,{signal:controller.signal,cache:'no-store'}).then(async response=>{
          if(!response.ok)throw new Error();const data=await response.json();if(epoch===generation)lyrics=parseLyrics(data.text);
        }).catch(()=>{}).finally(()=>{clearTimeout(timeout);if(epoch===generation)lyricsLoading=false;});
        audio.src=soundUrl(track);audio.volume=volume;audio.load();
        const upcoming=q.tracks[q.index+1]??(q.repeat==='all'&&q.tracks.length>1?q.tracks[0]:undefined);
        if(preloadAudio){if(upcoming){preloadAudio.src=soundUrl(upcoming);preloadAudio.load();}else{preloadAudio.removeAttribute('src');preloadAudio.load();}}
        whenMusicOwns(describeTrack);
      }
      if(q.playing&&audio.ended&&!collector)beginStatistics(track);
      if(q.playing&&audio.paused&&!starting){const generation=epoch;starting=true;void audio.play().catch(()=>{if(epoch===generation){error=unplayable('playback_unavailable_check_the_format_the');musicQueue.update(q=>({...q,playing:false}));}}).finally(()=>{starting=false;if(epoch!==generation&&get(musicQueue).playing){void audio.play().catch(()=>{});}});}
      else if(!q.playing)audio.pause();
    });
    // The queue kept from the last visit may predate a heart or a correction.
    const restored=get(musicQueue);const resumed=restored.tracks[restored.index];
    if(resumed&&!resumed.online)void trackDetail(resumed.id).then(correctTrack).catch(()=>{});
    const logout=onSessionGenerationChange(()=>clearMusic());
    const videoPlay=(event:Event)=>{if(event.target instanceof HTMLVideoElement)musicQueue.update(q=>({...q,playing:false}));};
    document.addEventListener('play',videoPlay,true);
    const releaseSession=ownMusicSession(()=>{setHandlers({play:()=>musicQueue.update(q=>({...q,playing:true})),pause:()=>musicQueue.update(q=>({...q,playing:false})),nexttrack:skipMusic,previoustrack:previous,seekto:details=>{if(details.seekTime!==undefined)musicSeek(details.seekTime);}});describeTrack();});
    return()=>{clearRetry();collector?.stop();unsubscribe();logout();pending?.abort();epoch++;audio.pause();audio.removeAttribute('src');audio.load();if(preloadAudio){preloadAudio.removeAttribute('src');preloadAudio.load();}document.removeEventListener('play',videoPlay,true);releaseSession();};
  });
</script>
<svelte:window onkeydown={event=>{if(event.key==='Escape'&&queueOpen&&!event.defaultPrevented)queueOpen=false;}} />
<audio bind:this={audio} preload="auto" ontimeupdate={()=>position=audio.currentTime} ondurationchange={()=>duration=Number.isFinite(audio.duration)?audio.duration:0} onplaying={()=>{retryCount=0;error='';}} onplay={()=>{if(!$musicQueue.playing){audio.pause();return;}paused=false;document.querySelectorAll('video').forEach(video=>video.pause());}} onpause={()=>paused=true} onended={musicEnded} onerror={handleAudioError}></audio>
{#snippet transport()}
  <div class="transport">
    <button type="button" class="mode" aria-pressed={Boolean($musicQueue.order)} onclick={toggleShuffle} aria-label={$t('shuffle_the_queue')} title={$t('shuffle_the_queue')}><Icon name="shuffle" size={18} /></button>
    <button type="button" class="solid" onclick={previous} aria-label={$t('previous_track')}><Icon name="chapter-prev" size={24} /></button>
    <button type="button" class="solid play" onclick={toggle} aria-label={paused?$t('play_the_music'):$t('pause_the_music')}><Icon name={paused?'play':'pause'} size={26} /></button>
    <button type="button" class="solid" onclick={skipMusic} aria-label={$t('next_track')}><Icon name="chapter-next" size={24} /></button>
    <button type="button" class="mode" aria-pressed={$musicQueue.repeat!=='off'} onclick={cycleRepeat} aria-label={$t('music_repeat')} title={$musicQueue.repeat==='one'?$t('repeat_one'):$musicQueue.repeat==='all'?$t('repeat_all'):$t('music_repeat')}><Icon name="repeat" size={18} />{#if $musicQueue.repeat==='one'}<span class="once">1</span>{/if}</button>
  </div>
{/snippet}
{#snippet timeline()}
  <div class="timeline"><span>{clock(shownPosition)}</span><MusicRange value={shownPosition} max={duration||1} step={0.1} label={$t('position_in_the_track')} valuetext={`${clock(shownPosition)} / ${clock(duration)}`} oninput={value=>scrub=value} onchange={value=>{musicSeek(value);scrub=null;}} /><span>{clock(duration)}</span></div>
{/snippet}
{#snippet volumeControl()}
  <div class="volume"><button type="button" onclick={()=>setVolume(volume>0?0:audible)} aria-pressed={volume===0} aria-label={$t('mute_the_music')}><Icon name={volume===0?'muted':'volume'} size={18} /></button><MusicRange value={volume} max={1} step={0.01} label={$t('music_volume')} oninput={setVolume} /></div>
{/snippet}
{#if visible&&current}
  <section class="music-player" aria-label={$t('music_player')} bind:this={playerElement}>
    <div class="progress" style:--done={`${duration?Math.min(100,position/duration*100):0}%`} aria-hidden="true"></div>
    <div class="bar">
      <div class="now">
        <button type="button" class="art" onclick={()=>openFullScreen()} aria-haspopup="dialog" aria-label={$t('open_the_player')} title={$t('open_the_player')}><MusicArtwork src={current.coverUrl} label={current.album||current.title} /><span class="expand"><Icon name="chevron-up" size={22} /></span></button>
        <div class="copy"><strong>{current.title}</strong><small><MusicLinks track={current} /></small></div>
        <FavoriteButton track={current} />
      </div>
      <div class="centre">{@render transport()}{@render timeline()}</div>
      <div class="extras">
        {@render volumeControl()}
        <button type="button" aria-haspopup="dialog" onclick={()=>openFullScreen('lyrics')} aria-label={$t('lyrics')} title={$t('lyrics')}><Icon name="lyrics" size={20} /></button>
        <button type="button" aria-haspopup="dialog" aria-expanded={queueOpen} onclick={()=>queueOpen=!queueOpen} aria-label={$t('queue_title')} title={$t('queue_title')}><Icon name="playlist" size={20} /></button>
        <button type="button" onclick={clearMusic} aria-label={$t('stop_and_clear_the_queue')} title={$t('stop_and_clear_the_queue')}><Icon name="close" size={18} /></button>
      </div>
      <div class="compact"><button type="button" class="solid" onclick={toggle} aria-label={paused?$t('play_the_music'):$t('pause_the_music')}><Icon name={paused?'play':'pause'} size={24} /></button><button type="button" class="solid" onclick={skipMusic} aria-label={$t('next_track')}><Icon name="chapter-next" size={24} /></button></div>
    </div>
    {#if error}<p class="playback-error" role="alert">{error}</p>{/if}
  </section>
  {#if queueOpen}
    <div class="queue-panel" role="dialog" tabindex="-1" aria-label={$t('queue_title')}>
      <header><h2>{$t('queue_title')}</h2><button type="button" onclick={()=>queueOpen=false} aria-label={$t('close')}><Icon name="close" size={18} /></button></header>
      <div><MusicQueue /></div>
    </div>
  {/if}
  {#if fullScreen}
    <NowPlaying track={current} bind:pane {lyrics} {lyricsLoading} position={()=>audio.currentTime} {error} onseek={lyricsSeek} onclose={closeFullScreen} {timeline} {transport} volume={volumeControl} />
  {/if}
{/if}
{#if editor.target}{#await import('./MusicEditor.svelte') then { default: MusicEditor }}<MusicEditor target={editor.target} />{/await}{/if}
<style>
  :global(body.music-playing) { padding-bottom: calc(var(--music-player-height, 88px) + 24px); }
  .music-player { position: fixed; inset: auto 0 0; z-index: 120; padding-bottom: env(safe-area-inset-bottom, 0px); background: color-mix(in srgb, var(--bg-2) 94%, transparent); backdrop-filter: blur(24px); border-top: 1px solid var(--line); color: var(--tx); }
  .bar { display: grid; grid-template-columns: minmax(0, 1fr) minmax(320px, 1.3fr) minmax(0, 1fr); align-items: center; gap: 28px; max-width: var(--maxw); margin: 0 auto; padding: 10px var(--gutter); }
  button { display: inline-flex; align-items: center; justify-content: center; flex: none; width: 42px; height: 42px; min-height: 42px; padding: 0; border: 0; border-radius: var(--r-sm); background: none; color: inherit; cursor: pointer; transition: background-color var(--t-fast) ease, color var(--t-fast) ease, transform var(--t-fast) var(--ease); }
  button:hover { background: var(--pn-2); }
  button:active { transform: scale(0.94); }

  .now { display: flex; align-items: center; gap: 14px; min-width: 0; }
  .art { position: relative; width: 58px; height: 58px; border-radius: var(--radius-sm); overflow: hidden; box-shadow: 0 4px 14px var(--shadow-c); }
  .expand { position: absolute; inset: 0; display: grid; place-items: center; background: rgb(6 8 14 / 0.55); color: #fff; opacity: 0; transition: opacity var(--t-fast) ease; }
  .art:is(:hover, :focus-visible) .expand { opacity: 1; }
  .copy { min-width: 0; }
  .copy > * { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; line-height: 1.45; }
  strong { font-size: 15px; font-weight: 700; }
  small { font-size: 13px; font-weight: 500; color: var(--mu); }

  .transport { display: flex; align-items: center; justify-content: center; gap: 10px; }
  .solid :global(svg) { fill: currentColor; }
  .play { width: 46px; height: 46px; }
  .solid.play :global(path), .compact :global(path) { stroke-width: 2.6; }
  .mode { position: relative; width: 38px; height: 38px; min-height: 38px; color: var(--mu); }
  .mode[aria-pressed='true'] { color: var(--ac); background: var(--ac-soft); }
  .once { position: absolute; top: 4px; right: 4px; font-size: 10px; font-weight: 800; line-height: 1; }
  .timeline { display: flex; align-items: center; gap: 10px; font-size: 12px; font-weight: 600; font-variant-numeric: tabular-nums; color: var(--mu); }
  .timeline span { min-width: 34px; }
  .timeline span:first-child { text-align: right; }

  .extras { display: flex; align-items: center; justify-content: flex-end; gap: 4px; min-width: 0; color: var(--mu); }
  .extras button:hover, .extras [aria-expanded='true'] { color: var(--tx); }
  .extras [aria-expanded='true'] { background: var(--pn-2); }
  .volume { display: flex; flex: 1; align-items: center; gap: 4px; min-width: 0; max-width: 170px; margin-right: 8px; color: var(--mu); }
  .compact, .progress { display: none; }
  .playback-error { margin: 0; padding: 10px var(--gutter); background: var(--err-soft); color: var(--err); font-size: 13px; font-weight: 600; line-height: 1.5; overflow-wrap: anywhere; }

  .queue-panel { position: fixed; right: 16px; bottom: calc(var(--music-player-height, 88px) + 12px); z-index: 121; display: flex; flex-direction: column; width: 400px; max-height: min(640px, calc(100dvh - var(--music-player-height, 88px) - 100px)); border: 1px solid var(--line); border-radius: var(--r-lg); background: var(--bg-3); color: var(--tx); box-shadow: var(--shadow); animation: up var(--t-med) var(--ease); }
  @keyframes up { from { opacity: 0; transform: translateY(12px); } }
  .queue-panel header { display: flex; align-items: center; justify-content: space-between; padding: 14px 12px 8px 20px; }
  .queue-panel h2 { margin: 0; font-size: 18px; font-weight: 800; letter-spacing: -0.02em; }
  .queue-panel > div { min-height: 0; overflow-y: auto; overscroll-behavior: contain; padding: 0 12px 16px; }

  /* The same controls, larger, in the full-screen player. */
  :global(.now-playing) .transport { justify-content: space-between; gap: 0; max-width: 420px; width: 100%; margin: 0 auto; }
  :global(.now-playing) .transport :is(.solid, .mode) { width: 52px; height: 52px; min-height: 52px; border-radius: var(--r-lg); }
  :global(.now-playing) .transport .play { width: 68px; height: 68px; }
  :global(.now-playing) .transport .solid :global(svg) { width: 32px; height: 32px; }
  :global(.now-playing) .transport .play :global(svg) { width: 42px; height: 42px; }
  :global(.now-playing) .mode[aria-pressed='true'] { color: #14161d; background: rgb(255 255 255 / 0.9); }
  :global(.now-playing) .timeline span:first-child { text-align: left; }
  :global(.now-playing) .timeline span:last-child { text-align: right; }
  :global(.now-playing) .volume { margin-left: -12px; max-width: none; }

  @media (max-width: 360px) { :global(.now-playing) .transport :is(.solid, .mode) { width: 46px; } :global(.now-playing) .transport .play { width: 60px; } }

  @media (max-width: 1180px) { .bar > .extras > .volume { display: none; } .bar { grid-template-columns: minmax(0, 1fr) minmax(300px, 1.2fr) auto; } }
  @media (max-width: 900px) {
    .bar { grid-template-columns: minmax(0, 1fr) auto; gap: 8px; padding: 8px 12px; }
    .centre, .extras, .queue-panel { display: none; }
    .compact { display: flex; gap: 2px; }
    .compact button { width: 46px; height: 46px; }
    .progress { display: block; position: absolute; inset: 0 0 auto; height: 2px; background: linear-gradient(90deg, var(--ac) var(--done, 0%), transparent var(--done, 0%)); }
    /* The whole left side opens the player; the links are there. */
    .now { position: relative; gap: 12px; }
    .art { position: static; width: 46px; height: 46px; }
    /* A transform or a filter while pressed would shrink the tap area below the finger. */
    .art:active { transform: none; filter: none; }
    .art::after { content: ''; position: absolute; inset: 0; z-index: 1; }
    .art .expand { display: none; }
    .copy { pointer-events: none; }
  }
</style>
