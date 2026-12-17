import { readPackets, writeFlac } from './mp4';

/** FFmpeg names of the codecs compiled into decoder.wasm, in the order `audio_open` expects. */
export const CLIENT_CODECS = ['ac3', 'eac3', 'dts', 'truehd'] as const;
export type ClientCodec = typeof CLIENT_CODECS[number];

type Exports = { memory: WebAssembly.Memory; _initialize(): void } & Record<
  'audio_alloc' | 'audio_free' | 'audio_open' | 'audio_decode' | 'audio_pad' | 'audio_rate' | 'audio_channels' | 'audio_window' | 'audio_header' | 'audio_data' | 'audio_duration' | 'audio_encode' | 'audio_close',
  (...values: number[]) => number>;

export interface WindowRequest { codec: ClientCodec; stereo: boolean; /** Film seconds. */ start: number; length: number; bytes: ArrayBuffer }

/** Samples further than this from their packet's timestamp mean packets are missing. */
const GAP_SECONDS = .1;

export async function createDecoder(module: WebAssembly.Module) {
  // libc's files, clock and environment: nothing here needs them.
  const nothing = new Proxy({}, { get: () => () => 0, has: () => true });
  const { exports } = await WebAssembly.instantiate(module, { env: nothing, wasi_snapshot_preview1: nothing } as unknown as WebAssembly.Imports);
  const audio = exports as unknown as Exports;
  audio._initialize();
  // The format of the first decoded window is kept for the whole film.
  let channels = 0, rate = 0;
  const check = (status: number) => { if (status < 0) throw new Error(`audio decoder error ${status}`); return status; };
  // The memory can grow (and its buffer be replaced) on any call.
  const copy = (pointer: number, size: number) => new Uint8Array(audio.memory.buffer, pointer, size).slice();

  /** Decodes one window of copied packets to FLAC covering exactly `[start, start + length)`. */
  return (request: WindowRequest): Uint8Array<ArrayBuffer> => {
    const packets = readPackets(new Uint8Array(request.bytes));
    check(audio.audio_open(CLIENT_CODECS.indexOf(request.codec), Number(request.stereo), channels, rate));
    const input = audio.audio_alloc(packets.reduce((size, packet) => Math.max(size, packet.data.length), 0));
    if (!input) throw new Error('audio decoder memory');
    try {
      // Container timestamps are often rounded to the millisecond: the mean gives every
      // window the same origin, so they join without a click.
      let samples = 0, origins = 0, counted = 0;
      for (const packet of packets) {
        new Uint8Array(audio.memory.buffer, input, packet.data.length).set(packet.data);
        if (counted) {
          const missing = Math.round((packet.time - origins / counted) * audio.audio_rate()) - samples;
          if (missing > GAP_SECONDS * audio.audio_rate()) {
            // Never more than the window: a wild timestamp must not exhaust the memory.
            const pad = Math.min(missing, Math.round((request.length + 2) * audio.audio_rate()));
            check(audio.audio_pad(pad)); samples += pad;
          }
        }
        const decoded = check(audio.audio_decode(input, packet.data.length));
        if (!decoded) continue;
        origins += packet.time - samples / audio.audio_rate(); counted++;
        samples += decoded;
      }
      const frameRate = audio.audio_rate() || 48000;
      const first = Math.round(request.start * frameRate), origin = counted ? Math.round(origins / counted * frameRate) : 0;
      check(audio.audio_window(first - origin, Math.floor(request.length * frameRate)));
      if (counted) { channels = audio.audio_channels(); rate = frameRate; }
      const info = copy(audio.audio_header(), 34), frames: { data: Uint8Array; duration: number }[] = [];
      for (let size = check(audio.audio_encode()); size > 0; size = check(audio.audio_encode())) {
        frames.push({ data: copy(audio.audio_data(), size), duration: audio.audio_duration() });
      }
      return writeFlac({ channels: audio.audio_channels(), rate: frameRate, info }, first, frames);
    } finally { audio.audio_free(input); audio.audio_close(); }
  };
}
