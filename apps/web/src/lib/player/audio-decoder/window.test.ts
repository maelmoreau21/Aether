import { describe, expect, it } from 'vitest';
import wasm from './decoder.wasm?url&inline';
import packets from './eac3-window.m4s?url&inline';
import { readPackets } from './mp4';
import { createDecoder } from './window';

const read = async (url: string) => (await fetch(url)).arrayBuffer();
// E-AC-3 5.1 packets from 9.024 to 10.496 s, as the Node copies them (FFmpeg 7, synthetic tones).
const original = await read(packets);
const bytes = () => original.slice(0);
const module = await WebAssembly.compile(await read(wasm));
const decoder = () => createDecoder(module);

/** Frame sizes and durations of the segment, its channel count and its first sample. */
function inspect(segment: Uint8Array) {
  const view = new DataView(segment.buffer, segment.byteOffset, segment.byteLength);
  const at = (type: string) => { const text = new TextDecoder('latin1').decode(segment); return text.indexOf(type) + 4; };
  const trun = at('trun'), count = view.getUint32(trun + 4);
  const frames = Array.from({ length: count }, (_, i) => ({ duration: view.getUint32(trun + 12 + i * 8), size: view.getUint32(trun + 16 + i * 8) }));
  const moof = at('moof') - 8, data = moof + view.getInt32(trun + 8);
  return { channels: view.getUint16(at('fLaC') + 16), start: Number(view.getBigUint64(at('tfdt') + 4)), frames, data, total: segment.length };
}

describe('cinema audio decoded on the device', () => {
  it('reads the copied packets at their film time', () => {
    const copied = readPackets(new Uint8Array(bytes()));
    expect(copied).toHaveLength(47);
    expect(copied[0].time).toBeGreaterThan(8.99);
    expect(copied[0].time).toBeLessThan(9.04);
    expect(copied.at(-1)!.time - copied[0].time).toBeCloseTo(46 * .032, 2);
    expect([...copied[0].data.subarray(0, 2)]).toEqual([0x0b, 0x77]);
  });

  it('fills the exact window with FLAC, in stereo or with every channel', async () => {
    for (const [stereo, channels] of [[true, 2], [false, 6]] as const) {
      const output = inspect((await decoder())({ codec: 'eac3', stereo, start: 10, length: 10, bytes: bytes() }));
      expect(output.channels).toBe(channels);
      expect(output.start).toBe(480000);
      expect(output.frames.reduce((sum, frame) => sum + frame.duration, 0)).toBe(480000);
      expect(output.data + output.frames.reduce((sum, frame) => sum + frame.size, 0)).toBe(output.total);
      // Half a second of tones, then silence where no packet exists.
      expect(output.frames[2].size).toBeGreaterThan(output.frames[50].size * 10);
    }
  });

  it('gives silence, in the film format, for a window without packets', async () => {
    const decode = await decoder();
    decode({ codec: 'eac3', stereo: false, start: 0, length: 10, bytes: bytes() });
    // What FFmpeg writes once the track has ended: a header without its size, and no fragment.
    const empty = new Uint8Array([0, 0, 0, 8, 102, 116, 121, 112, 0, 0, 0, 0, 109, 111, 111, 118, 1, 2, 3, 4]).buffer;
    const output = inspect(decode({ codec: 'eac3', stereo: false, start: 20, length: 2.5, bytes: empty }));
    expect(output.channels).toBe(6);
    expect(output.frames.reduce((sum, frame) => sum + frame.duration, 0)).toBe(120000);
  });

  it('skips damaged packets and refuses a truncated answer', async () => {
    const decode = await decoder();
    const damaged = new Uint8Array(bytes());
    for (const packet of readPackets(damaged).slice(33, 38)) packet.data.fill(0xff);
    expect(inspect(decode({ codec: 'eac3', stereo: true, start: 10, length: 1, bytes: damaged.buffer })).frames).toHaveLength(10);
    expect(() => decode({ codec: 'eac3', stereo: true, start: 10, length: 1, bytes: bytes().slice(0, 20000) })).toThrow();
  });
});
