import { ExternalAudio } from './external-audio';

import { tr } from '../i18n';
const MIME = 'audio/mp4; codecs="opus"';
const SECONDS = 10;
export interface AudioTimeline { duration?: number; position?: number; mode?: 'absolute' | 'rebased'; trackId?: string }

// The original MP4 supplies the video index. Only short packet-copy audio
// windows enter MSE; no WebAudio graph, decoding, channel conversion or encoder
// (DecodedAudio converts the windows of codecs the browser lacks).
export class SegmentedAudio extends ExternalAudio {
  static supported() { return typeof MediaSource !== 'undefined' && MediaSource.isTypeSupported(MIME); }
  protected readonly mime: string = MIME;
  protected readonly maxBytes: number = 16 * 1024 * 1024;
  private mediaSource = new MediaSource();
  private buffer?: SourceBuffer;
  private objectUrl = URL.createObjectURL(this.mediaSource);
  private controller?: AbortController;
  private interval?: ReturnType<typeof setInterval>;
  private closed = false;
  private filling = false;
  private seekEpoch = 0;
  private seekController = new AbortController();
  private offsetSeconds: number;
  private loaded = new Set<number>();
  private prefix = '';
  private opened?: () => void;
  private rejectOpen?: (error: Error) => void;
  private loading = true;
  private rejectLoad?: (error: Error) => void;
  private activated = false;
  private preparationError?: Error;
  private rejectBuffer?: (error: Error) => void;
  private pendingUpdates = new Set<() => void>();

  constructor(private element: HTMLVideoElement, offset: number, private reportError: (message: string) => void, private timeline?: AudioTimeline) {
    super(element, offset, reportError); this.offsetSeconds = offset;
  }
  /** Turns a received window into what the SourceBuffer takes: by default, the packets as they are. */
  protected convert?(bytes: ArrayBuffer, start: number, length: number, signal: AbortSignal): Promise<ArrayBuffer>;
  private position() { return !this.activated && this.timeline?.position !== undefined ? this.timeline.position : this.element.currentTime; }
  private duration() { return this.timeline?.duration ?? this.element.duration; }
  async preload(prefix: string, position: number | Promise<number>) {
    const saved = await position;
    if (this.closed) throw new Error(tr('player_closed'));
    this.timeline = { ...this.timeline, position: Number.isFinite(saved) ? Math.max(0, Math.min(saved, Math.max(0, this.duration() - .05))) : 0 };
    await this.load(prefix, false);
  }
  override async load(prefix: string, activate = true) {
    this.prefix = prefix;
    const legacyIndex = /audio-(\d+)-chunk-$/.exec(prefix)?.[1];
    // MP4 track IDs in opus-{id} are not ffprobe stream indices. Preserve the
    // descriptor's logical identity instead of inferring it from that URL.
    const trackId = this.timeline?.trackId ?? (legacyIndex ? `internal-${legacyIndex}` : undefined);
    if(trackId)this.audio.dataset.internalAudioTrack=trackId;
    const failed = new Promise<never>((_, reject) => { this.rejectLoad = reject; });
    const opened = new Promise<void>((resolve, reject) => {
      this.rejectOpen = reject;
      this.opened = () => {
        try {
          this.buffer = this.mediaSource.addSourceBuffer(this.mime);
          this.mediaSource.duration = this.duration();
          // A replacement track loads while the previous presentation advances.
          // Keep following its current window even before audio metadata/seek
          // completes, otherwise crossing a boundary can deadlock ready().
          this.element.addEventListener('seeking', this.seekChanged);
          this.interval = setInterval(this.schedule, 250);
          this.rejectOpen = undefined;
          resolve();
        } catch (error) { reject(error); }
      };
      this.mediaSource.addEventListener('sourceopen', this.opened, {once:true});
    });
    // Set src before waiting for sourceopen. The audio metadata wait completes
    // only once the first bounded window has arrived.
    const mediaLoad = super.load(this.objectUrl, false, this.mime, this.timeline?.position);
    try {
      await Promise.race([Promise.all([mediaLoad, (async()=>{await opened;await this.fill(true);})()]), failed]);
      if (this.closed) throw new Error(tr('player_closed'));
      this.loading = false; this.rejectLoad = undefined;
      if (activate) this.activate();
    } catch (error) { this.destroy(); throw error; }
  }
  private seekChanged = () => {this.seekEpoch++;this.seekController.abort();this.seekController=new AbortController();this.controller?.abort();this.schedule();};
  private schedule = () => { if (this.preparationError) return; void this.fill(this.loading).catch(error => {
    if (this.closed) return;
    if (!this.activated) {
      // A loaded candidate still belongs to the replacement transaction until
      // activate(). Its next window can fail while commit buffering is pending;
      // never route that error through the current presentation's fatal handler.
      this.preparationError = error instanceof Error ? error : new Error(String(error));
      clearInterval(this.interval);
      this.rejectLoad?.(this.preparationError);
      this.rejectBuffer?.(this.preparationError);
    }
    else {
      // A terminal window failure requires an explicit player retry. Keeping
      // the interval alive would prepare the same failed window four times/s.
      this.preparationError = error instanceof Error ? error : new Error(String(error));
      clearInterval(this.interval);
      this.element.pause();this.reportError(this.preparationError.message);
    }
  }); };
  override activate() {
    this.assertReady();
    super.activate(); this.activated = true;
  }
  override assertReady() {
    super.assertReady();
    if (this.preparationError) throw this.preparationError;
  }
  override async bufferForPlayback() {
    if (this.preparationError) throw this.preparationError;
    const failed = new Promise<never>((_, reject) => { this.rejectBuffer = reject; });
    try { await Promise.race([super.bufferForPlayback(), failed]); }
    catch (error) { super.pause(); throw error; }
    finally { this.rejectBuffer = undefined; }
  }
  private async idle(signal?: AbortSignal) {
    if (signal?.aborted) throw new Error(tr('audio_seek_replaced'));
    if (!this.buffer?.updating) return;
    const buffer = this.buffer;
    await new Promise<void>((resolve,reject)=>{
      const done=()=>{cleanup();resolve();};
      const fail=()=>{cleanup();reject(new Error(tr('opus_segment_rejected_by_the_browser')));};
      const cancel=()=>{cleanup();reject(new Error(tr('player_closed')));};
      const superseded=()=>{cleanup();reject(new Error(tr('audio_seek_replaced')));};
      const timeout=setTimeout(()=>{cleanup();reject(new Error(tr('opus_segment_buffering_timed_out_after')));},10000);
      const cleanup=()=>{clearTimeout(timeout);this.pendingUpdates.delete(cancel);buffer.removeEventListener('updateend',done);buffer.removeEventListener('error',fail);buffer.removeEventListener('abort',fail);signal?.removeEventListener('abort',superseded);};
      this.pendingUpdates.add(cancel);
      buffer.addEventListener('updateend',done,{once:true});buffer.addEventListener('error',fail,{once:true});buffer.addEventListener('abort',fail,{once:true});
      signal?.addEventListener('abort',superseded,{once:true});
      if(this.closed)cancel();else if(signal?.aborted)superseded();
    });
  }
  private async fill(onlyCurrent = false) {
    if (this.closed || this.filling || !this.buffer || this.mediaSource.readyState === 'closed') return;
    this.filling = true;
    const epoch = this.seekEpoch;
    const signal = this.seekController?.signal;
    const target = Math.max(0, this.position() - this.offsetSeconds);
    const current = Math.floor(target / SECONDS);
    try {
      // At most the current window and one ahead; never copy the full episode.
      // Keep ordinary startup dedicated to the current window. Close to its
      // end, the decoder may need packets from the next window to complete a
      // seek/HAVE_FUTURE_DATA; waiting for load() first would deadlock startup.
      // Give the Node and a mobile connection (4G handoffs) enough headroom to
      // prepare upcoming windows during playback without starving the buffer.
      const remaining = (current + 1) * SECONDS - target;
      const chunks = onlyCurrent
        ? (remaining <= .5 ? [current, current + 1] : [current])
        : (remaining <= 8 ? [current, current + 1, current + 2] : [current, current + 1]);
      for (const chunk of chunks) {
        if (this.closed || epoch !== this.seekEpoch) return;
        // No window starts after the end; the last one must not pass for it below.
        if (chunk * SECONDS >= this.duration()) continue;
        const retained=()=>{
          const ranges=this.buffer!.buffered;
          return Array.from({length:ranges.length},(_,i)=>i).some(i=>ranges.start(i)<=chunk*SECONDS+.05 && ranges.end(i)>=Math.min(this.duration(),(chunk+1)*SECONDS)-.05);
        };
        if(retained())this.loaded.add(chunk);else this.loaded.delete(chunk);
        if (this.loaded.has(chunk) || this.closed) continue;
        const controller = new AbortController(); this.controller = controller;
        const timeout = setTimeout(()=>controller.abort(), 20000);
        const started=performance.now();
        let bytes: ArrayBuffer;
        try {
          let data: Uint8Array<ArrayBuffer> | undefined;
          let lastError: unknown;
          for (let attempt = 0; attempt < 3; attempt++) {
            if (this.closed || epoch !== this.seekEpoch) return;
            try {
              const response = await fetch(`${this.prefix}${chunk}`, {signal:controller.signal});
              if (!response.ok) {
                const retryable = response.status === 429 || response.status === 502 || response.status === 503 || response.status === 504;
                const err = new Error(`Préparation audio segment ${chunk} : HTTP ${response.status} (${response.headers.get('x-media-preparation-error') ?? 'source indisponible'}).`);
                if (retryable && attempt < 2) { lastError = err; await new Promise(r => setTimeout(r, attempt === 0 ? 400 : 900)); continue; }
                throw err;
              }
              const length = response.headers.get('content-length');
              const size = length === null ? undefined : Number(length);
              if (size !== undefined && (!Number.isFinite(size) || size <= 0 || size > this.maxBytes)) throw new Error(tr('invalid_audio_segment_size'));
              const reader=response.body?.getReader();if(!reader)throw new Error(tr('empty_audio_segment'));
              const parts:Uint8Array[]=[];let total=0;
              try {
                while(true){const {done,value}=await reader.read();if(done)break;total+=value.byteLength;
                  if(total>this.maxBytes){await reader.cancel();throw new Error(tr('audio_segment_too_large'));}parts.push(value);}
              } finally {reader.releaseLock();}
              if(total===0 || (size!==undefined && total!==size))throw new Error(tr('audio_segment_truncated'));
              data=new Uint8Array(total);let cursor=0;for(const part of parts){data.set(part,cursor);cursor+=part.byteLength;}
              break;
            } catch (err) {
              if (this.closed || epoch !== this.seekEpoch || controller.signal.aborted) throw err;
              lastError = err;
              if (attempt < 2) { await new Promise(r => setTimeout(r, attempt === 0 ? 400 : 900)); continue; }
              throw err;
            }
          }
          if (!data) throw lastError ?? new Error(tr('empty_audio_segment'));
          bytes=this.convert ? await this.convert(data.buffer,chunk*SECONDS,SECONDS,controller.signal) : data.buffer;
          console.info('[media audio]', {stage:'segment-ready',chunk,bytes:data.byteLength,elapsedMs:Math.round(performance.now()-started)});
        } catch (error) {
          if(this.closed || epoch!==this.seekEpoch)return;
          if(controller.signal.aborted) throw new Error(tr('audio_segment_preparation_cancelled_or_timed'));
          throw error;
        } finally {clearTimeout(timeout);if(this.controller===controller)this.controller=undefined;}
        if (this.closed || epoch !== this.seekEpoch) return;
        await this.idle(signal);
        if (this.closed || epoch !== this.seekEpoch) return;
        // An append from the previous seek may have completed while this
        // request was in flight. Reuse it instead of appending it twice.
        if(retained()){this.loaded.add(chunk);continue;}
        const start = chunk * SECONDS;
        this.buffer.timestampOffset = this.timeline?.mode === 'absolute' ? 0 : Math.max(0, start - 1);
        this.buffer.appendWindowEnd = Infinity;
        this.buffer.appendWindowStart = start;
        this.buffer.appendWindowEnd = Math.min(this.duration(), start + SECONDS);
        try {
          this.buffer.appendBuffer(bytes);await this.idle(signal);
        } catch (appendErr) {
          if (!(appendErr instanceof DOMException && appendErr.name === 'QuotaExceededError')) throw appendErr;
          for (const old of [...this.loaded]) {
            if (Math.abs(old - current) > 1 && !this.closed) {
              await this.idle(signal);if(this.closed || epoch !== this.seekEpoch)return;
              this.buffer.remove(old * SECONDS, (old + 1) * SECONDS);await this.idle(signal);this.loaded.delete(old);
            }
          }
          if (this.closed || epoch !== this.seekEpoch) return;
          this.buffer.timestampOffset = this.timeline?.mode === 'absolute' ? 0 : Math.max(0, start - 1);
          this.buffer.appendWindowEnd = Infinity;
          this.buffer.appendWindowStart = start;
          this.buffer.appendWindowEnd = Math.min(this.duration(), start + SECONDS);
          this.buffer.appendBuffer(bytes);await this.idle(signal);
        }
        this.loaded.add(chunk);
      }
      // Bound browser buffers even on long episodes and repeated seeks.
      for (const chunk of [...this.loaded]) {
        if (Math.abs(chunk-current)>3 && !this.closed) {
          await this.idle(signal);if(this.closed || epoch !== this.seekEpoch)return;this.buffer.remove(chunk*SECONDS,(chunk+1)*SECONDS);await this.idle(signal);this.loaded.delete(chunk);
        }
      }
      // Without EOS an Opus packet ending just before the video's final frame
      // looks like an infinite network stall. Appending after a backwards seek
      // reopens an ended MediaSource; do not reject that state above.
      const last = Math.ceil(this.duration() / SECONDS) - 1;
      if (!this.closed && epoch === this.seekEpoch && this.loaded.has(last) && this.mediaSource.readyState === 'open') {
        await this.idle(signal);
        if (!this.closed && epoch === this.seekEpoch && this.mediaSource.readyState === 'open') this.mediaSource.endOfStream();
      }
    } catch (error) {
      // Fetch errors already check the epoch. A SourceBuffer update can also
      // fail after a seek superseded this fill; its result must not invalidate
      // the new position or a replacement track transaction.
      if (!this.closed && epoch === this.seekEpoch) throw error;
    } finally {
      this.filling=false;
      // A seek may have arrived while fetch or SourceBuffer was finishing.
      // Start the latest position immediately instead of waiting for the timer.
      const latestWindow = Math.floor(Math.max(0, this.position() - this.offsetSeconds) / SECONDS);
      if (!this.closed && (epoch !== this.seekEpoch || latestWindow !== current)) this.schedule();
    }
  }
  override setOffset(seconds: number) {if(!Number.isFinite(seconds)||Math.abs(seconds)>30)return;this.offsetSeconds=seconds;super.setOffset(seconds);this.schedule();}
  override destroy() {
    if(this.closed)return;
    this.closed=true;clearInterval(this.interval);this.seekController.abort();this.controller?.abort();
    for(const cancel of this.pendingUpdates)cancel();
    this.element.removeEventListener('seeking',this.seekChanged);
    if(this.opened)this.mediaSource.removeEventListener('sourceopen',this.opened);
    this.rejectOpen?.(new Error(tr('player_closed')));this.rejectOpen=undefined;
    this.rejectLoad?.(new Error(tr('player_closed')));this.rejectLoad=undefined;
    this.rejectBuffer?.(new Error(tr('player_closed')));this.rejectBuffer=undefined;
    if(this.buffer?.updating){try{this.buffer.abort();}catch{/* MSE can already be closed. */}}
    super.destroy();URL.revokeObjectURL(this.objectUrl);
  }
}
