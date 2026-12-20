import { tr } from '../i18n';
import { CLIENT_CODECS, type ClientCodec } from './audio-decoder/window';
import { unsupportedAudio } from './compatibility';
import { SegmentedAudio, type AudioTimeline } from './segmented-audio';
import { audioIndex, audioTrack } from './transcode';
import type { Media, Source } from './types';

const MIME = 'audio/mp4; codecs="flac"';
// The smallest module using a vector instruction: decoder.wasm needs SIMD.
const SIMD = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11]);

/**
 * Cinema audio the browser cannot decode (E-AC-3, AC-3, DTS, TrueHD), decoded on this device.
 * The server only copies the original packets; a worker turns each window into lossless FLAC,
 * played by the same synchronized audio element as the other separate tracks.
 */
export class DecodedAudio extends SegmentedAudio {
  static override supported() {
    return typeof MediaSource !== 'undefined' && MediaSource.isTypeSupported(MIME)
      && typeof Worker !== 'undefined' && typeof WebAssembly !== 'undefined' && WebAssembly.validate(SIMD);
  }
  protected override readonly mime = MIME;
  protected override readonly maxBytes = 32 * 1024 * 1024;
  private worker = new Worker(new URL('./audio-decoder/worker.ts', import.meta.url), { type: 'module' });
  private requests = new Map<number, { resolve: (bytes: ArrayBuffer) => void; reject: (error: Error) => void }>();
  private nextRequest = 0;

  constructor(video: HTMLVideoElement, offset: number, onError: (message: string) => void, private film: AudioTimeline & { duration: number }, private codec: ClientCodec, private stereo: boolean) {
    super(video, offset, onError, { ...film, mode: 'absolute' });
    this.worker.onmessage = ({ data }: MessageEvent<{ id: number; bytes?: ArrayBuffer; error?: string }>) => {
      const request = this.requests.get(data.id); this.requests.delete(data.id);
      if (data.bytes) request?.resolve(data.bytes);
      else request?.reject(new Error(tr('client_audio_decoding_failed', { detail: data.error ?? '' })));
    };
    this.worker.onerror = event => this.rejectAll(tr('client_audio_decoding_failed', { detail: event.message ?? '' }));
  }
  private rejectAll(message: string) {
    for (const request of this.requests.values()) request.reject(new Error(message));
    this.requests.clear();
  }
  protected override convert(bytes: ArrayBuffer, start: number, length: number, signal: AbortSignal) {
    if (signal.aborted) return Promise.reject(new Error(tr('audio_segment_preparation_cancelled_or_timed')));
    return new Promise<ArrayBuffer>((resolve, reject) => {
      const id = this.nextRequest++;
      const onAbort = () => { this.requests.delete(id); reject(new Error(tr('audio_segment_preparation_cancelled_or_timed'))); };
      signal.addEventListener('abort', onAbort, { once: true });
      this.requests.set(id, {
        resolve: value => { signal.removeEventListener('abort', onAbort); resolve(value); },
        reject: err => { signal.removeEventListener('abort', onAbort); reject(err); },
      });
      this.worker.postMessage({ id, codec: this.codec, stereo: this.stereo, start, length: Math.min(length, this.film.duration - start), bytes }, [bytes]);
    });
  }
  override destroy() {
    this.worker.terminate();
    this.rejectAll(tr('player_closed'));
    super.destroy();
  }
}

/**
 * The same source with its audio decoded on this device, when the browser cannot play the
 * chosen track (`force`: when it claimed it could and produced no sound).
 */
export function withClientAudio(media: Media | undefined, source: Source, canPlay: (mime: string) => string, force = false): Source {
  if (!media?.clientAudio || source.clientAudio || source.externalAudioUrl || source.audioSegmentUrl) return source;
  const index = audioIndex(media, source);
  const codec = CLIENT_CODECS.find(name => name === audioTrack(media, index)?.codec_name);
  if (index === undefined || !codec || !DecodedAudio.supported()) return source;
  if (!force && !source.transcodeOnly && !unsupportedAudio({ ...source, audioTrackId: `internal-${index}` }, canPlay)) return source;
  return { ...source, clientAudio: codec, audioSegmentUrl: `${media.clientAudio.url}${index}-chunk-`, audioSegmentMode: 'absolute', durationSeconds: media.clientAudio.durationSeconds };
}
