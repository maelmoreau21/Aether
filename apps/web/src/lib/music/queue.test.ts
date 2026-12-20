import {get} from 'svelte/store';
import {afterEach,describe,it,expect,vi} from 'vitest';
import {musicQueue,playMusic,nextMusic,removeMusic,moveMusic,toggleShuffle,clearMusic,enqueueMusic,playNext,shuffleTracks} from './queue';
const tracks=Array.from({length:3},(_,i)=>({id:String(i),title:`Track ${i}`,artist:'Artist',album:'Album',mime:'audio/ogg',codec:'opus',duration:12}));
afterEach(clearMusic);
describe('music queue',()=>{
  it('advances and stops at the end unless repetition is requested',()=>{
    playMusic(tracks,1);nextMusic();expect(get(musicQueue).index).toBe(2);nextMusic(true);expect(get(musicQueue).playing).toBe(false);
    musicQueue.update(q=>({...q,repeat:'all'}));nextMusic(true);expect(get(musicQueue).index).toBe(0);expect(get(musicQueue).playing).toBe(true);
  });
  it('preserves the current title during shuffle and removal before it',()=>{
    playMusic(tracks,1);removeMusic(0);expect(get(musicQueue).tracks[get(musicQueue).index].id).toBe('1');toggleShuffle();expect(get(musicQueue).tracks[0].id).toBe('1');
    expect(new Set(get(musicQueue).tracks.map(t=>t.id)).size).toBe(2);
  });
  it('restores the original order when shuffle is turned off, around the current title',()=>{
    const many=Array.from({length:40},(_,i)=>({...tracks[0],id:String(i)}));
    shuffleTracks(many);const playing=get(musicQueue).tracks[0].id;expect(get(musicQueue).index).toBe(0);expect(get(musicQueue).order).toHaveLength(40);
    enqueueMusic({...tracks[0],id:'late'});toggleShuffle();
    expect(get(musicQueue).tracks.map(t=>t.id)).toEqual([...many.map(t=>t.id),'late']);expect(get(musicQueue).tracks[get(musicQueue).index].id).toBe(playing);expect(get(musicQueue).order).toBeUndefined();
  });
  it('plays a title next without interrupting the current one',()=>{
    playNext(tracks[0]);expect(get(musicQueue).playing).toBe(true);
    playMusic(tracks,0);playNext({...tracks[0],id:'next'});expect(get(musicQueue).tracks.map(t=>t.id)).toEqual(['0','next','1','2']);expect(get(musicQueue).index).toBe(0);
  });
  it('reorders tracks while keeping the active index aligned',()=>{
    playMusic(tracks,1);moveMusic(2,0);expect(get(musicQueue).tracks.map(t=>t.id)).toEqual(['2','0','1']);expect(get(musicQueue).index).toBe(2);
    moveMusic(2,1);expect(get(musicQueue).tracks.map(t=>t.id)).toEqual(['2','1','0']);expect(get(musicQueue).index).toBe(1);
  });
  it('bounds the queue and clears private titles on session teardown',()=>{
    playMusic(Array.from({length:1000},(_,i)=>({...tracks[0],id:String(i)})),800);expect(get(musicQueue).tracks).toHaveLength(300);expect(get(musicQueue).tracks[get(musicQueue).index].id).toBe('800');
    playMusic(Array.from({length:700},()=>tracks[0]));enqueueMusic(tracks[1]);expect(get(musicQueue).tracks).toHaveLength(500);clearMusic();expect(get(musicQueue).tracks).toEqual([]);
  });
  it('stores the queue in sessionStorage rather than localStorage',async()=>{
    const makeStorage=()=>{const data=new Map<string,string>();return{getItem:(k:string)=>data.get(k)??null,setItem:(k:string,v:string)=>{data.set(k,v);},removeItem:(k:string)=>{data.delete(k);}};};
    const local=makeStorage();const session=makeStorage();
    local.setItem('aether.music.queue',JSON.stringify({tracks:[tracks[0]],index:0,repeat:'off'}));
    vi.stubGlobal('localStorage',local);vi.stubGlobal('sessionStorage',session);
    try{
      vi.resetModules();
      const mod=await import('./queue');
      expect(get(mod.musicQueue).tracks).toEqual([]);
      expect(local.getItem('aether.music.queue')).toBeNull();
      mod.playMusic([tracks[0]]);
      expect(local.getItem('aether.music.queue')).toBeNull();
      expect(JSON.parse(session.getItem('aether.music.queue')??'{}').tracks).toHaveLength(1);
    }finally{vi.unstubAllGlobals();}
  });
});
