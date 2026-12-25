import {get,writable} from 'svelte/store';
/** Where a title comes from when the library does not hold it. */
export interface OnlineSource {service:string;contentUrl:string;pageUrl?:string|null}
export interface MusicTrack {id:string;title:string;artist:string;album:string;albumArtist?:string;mime:string;codec:string;duration:number|null;coverUrl?:string|null;favorite?:boolean;online?:OnlineSource}
/** Address of the sound, always served by the Core. */
export const soundUrl=(track:MusicTrack)=>track.online?.contentUrl??`/api/v1/music/tracks/${encodeURIComponent(track.id)}/content`;
export interface MusicQueueState {tracks:MusicTrack[];index:number;playing:boolean;repeat:'off'|'all'|'one';/** Ids in their original order while shuffle is on. */order?:string[]}
const STORAGE_KEY='aether.music.queue';
function loadInitialQueue():MusicQueueState{
  const empty:MusicQueueState={tracks:[],index:0,playing:false,repeat:'off'};
  if(typeof localStorage!=='undefined'){try{localStorage.removeItem(STORAGE_KEY);}catch{/* Ignore storage errors. */}}
  if(typeof sessionStorage==='undefined')return empty;
  try{
    const raw=sessionStorage.getItem(STORAGE_KEY);
    if(!raw)return empty;
    const parsed=JSON.parse(raw) as Partial<MusicQueueState>;
    if(!Array.isArray(parsed.tracks))return empty;
    const tracks=parsed.tracks.slice(0,500).filter((t):t is MusicTrack=>Boolean(t&&typeof t.id==='string'&&typeof t.title==='string'));
    if(!tracks.length)return empty;
    const index=typeof parsed.index==='number'&&Number.isInteger(parsed.index)?Math.max(0,Math.min(parsed.index,tracks.length-1)):0;
    const repeat=parsed.repeat==='all'||parsed.repeat==='one'?parsed.repeat:'off';
    const order=Array.isArray(parsed.order)?parsed.order.slice(0,500).filter((id):id is string=>typeof id==='string'):undefined;
    return {tracks,index,playing:false,repeat,order};
  }catch{return empty;}
}
export const musicQueue=writable<MusicQueueState>(loadInitialQueue());
musicQueue.subscribe(q=>{
  if(typeof sessionStorage==='undefined')return;
  try{
    if(!q.tracks.length)sessionStorage.removeItem(STORAGE_KEY);
    else sessionStorage.setItem(STORAGE_KEY,JSON.stringify({tracks:q.tracks,index:q.index,repeat:q.repeat,order:q.order}));
  }catch{/* Ignore storage quota errors. */}
});
export function playMusic(tracks:MusicTrack[],index=0){if(!tracks.length)return;const start=Math.max(0,Math.min(index,tracks.length-1));const first=Math.max(0,start-100);musicQueue.set({tracks:tracks.slice(first,first+500),index:start-first,playing:true,repeat:get(musicQueue).repeat});}
export function enqueueMusic(track:MusicTrack){musicQueue.update(q=>q.tracks.length>=500?q:{...q,tracks:[...q.tracks,track]});}
/** Inserts a title right after the current one, or starts it when nothing is queued. */
export function playNext(track:MusicTrack){if(!get(musicQueue).tracks.length){playMusic([track]);return;}musicQueue.update(q=>q.tracks.length>=500?q:{...q,tracks:[...q.tracks.slice(0,q.index+1),track,...q.tracks.slice(q.index+1)]});}
export function nextMusic(ended=false){musicQueue.update(q=>{
  if(ended&&q.repeat==='one')return {...q,playing:true};
  if(q.index+1<q.tracks.length)return {...q,index:q.index+1,playing:true};
  return q.repeat==='all'?{...q,index:0,playing:true}:{...q,playing:false};
});}
export function removeMusic(index:number){musicQueue.update(q=>{const tracks=q.tracks.filter((_,i)=>i!==index);return {...q,tracks,index:Math.max(0,Math.min(q.index-(index<q.index?1:0),tracks.length-1)),playing:tracks.length>0&&q.playing};});}
export function moveMusic(from:number,to:number){musicQueue.update(q=>{
  if(from<0||to<0||from>=q.tracks.length||to>=q.tracks.length||from===to)return q;
  const tracks=[...q.tracks];const [moved]=tracks.splice(from,1);tracks.splice(to,0,moved);
  let index=q.index;
  if(q.index===from)index=to;
  else if(from<q.index&&to>=q.index)index=q.index-1;
  else if(from>q.index&&to<=q.index)index=q.index+1;
  return {...q,tracks,index};
});}
/** Turns shuffle on (current title first, the rest at random) or off (original order); playback is not interrupted. */
export function toggleShuffle(){musicQueue.update(q=>{
  if(!q.tracks.length)return q;
  const current=q.tracks[q.index];
  if(q.order){
    const rank=new Map(q.order.map((id,i)=>[id,i]));const last=rank.size;
    const tracks=[...q.tracks].sort((a,b)=>(rank.get(a.id)??last)-(rank.get(b.id)??last));
    return {...q,tracks,index:tracks.indexOf(current),order:undefined};
  }
  const rest=q.tracks.filter((_,i)=>i!==q.index);
  for(let i=rest.length-1;i>0;i--){const j=Math.floor(Math.random()*(i+1));[rest[i],rest[j]]=[rest[j],rest[i]];}
  return {...q,tracks:[current,...rest],index:0,order:q.tracks.map(track=>track.id)};
});}
/** Plays a selection at random, starting with a random title. */
export function shuffleTracks(tracks:MusicTrack[]){if(!tracks.length)return;playMusic(tracks,Math.floor(Math.random()*tracks.length));toggleShuffle();}
export function clearMusic(){musicQueue.set({tracks:[],index:0,playing:false,repeat:'off'});}
