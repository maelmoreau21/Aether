// The two fragmented MP4 shapes around the decoder: the Node's packet copy read into packets,
// and the decoded FLAC written back for Media Source Extensions.

/** Added to every packet time by the Node (`PACKET_TIMELINE_OFFSET_SECONDS`). */
const TIMELINE_OFFSET = 10;
export interface Packet { time: number; data: Uint8Array }

function* boxes(bytes: Uint8Array, start = 0, end = bytes.length): Generator<{ type: string; start: number; body: number; end: number }> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  while (end - start >= 8) {
    let size = view.getUint32(start), header = 8;
    if (size === 1 && end - start >= 16) { size = Number(view.getBigUint64(start + 8)); header = 16; }
    if (size === 0) size = end - start; // "until the end of the file"
    if (size < header || size > end - start) throw new Error('invalid MP4 box');
    yield { type: String.fromCharCode(...bytes.subarray(start + 4, start + 8)), start, body: start + header, end: start + size };
    start += size;
  }
}
function find(bytes: Uint8Array, path: string[], start = 0, end = bytes.length): { start: number; body: number; end: number } | undefined {
  for (const box of boxes(bytes, start, end)) {
    if (box.type === path[0]) return path.length === 1 ? box : find(bytes, path.slice(1), box.body, box.end);
  }
  return undefined;
}

/** Packets of the single track of an FFmpeg `default_base_moof` stream, in film seconds. */
export function readPackets(bytes: Uint8Array): Packet[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  // No packet in this window (the track ends before the picture): FFmpeg leaves no fragment,
  // and a header it could not complete.
  const fragments = [...boxes(bytes)].filter(box => box.type === 'moof');
  if (!fragments.length) return [];
  const mdhd = find(bytes, ['moov', 'trak', 'mdia', 'mdhd']);
  if (!mdhd) throw new Error('invalid MP4 header');
  const scale = view.getUint32(mdhd.body + (view.getUint8(mdhd.body) === 1 ? 20 : 12));
  if (!scale) throw new Error('invalid MP4 timescale');
  const packets: Packet[] = [];
  for (const moof of fragments) {
    const traf = find(bytes, ['traf'], moof.body, moof.end);
    const tfhd = traf && find(bytes, ['tfhd'], traf.body, traf.end), tfdt = traf && find(bytes, ['tfdt'], traf.body, traf.end);
    if (!tfhd || !tfdt) throw new Error('invalid MP4 fragment');
    let at = tfhd.body + 8, duration = 0, size = 0;
    const defaults = view.getUint32(tfhd.body) & 0xffffff;
    if (defaults & 1) at += 8;
    if (defaults & 2) at += 4;
    if (defaults & 8) { duration = view.getUint32(at); at += 4; }
    if (defaults & 16) size = view.getUint32(at);
    let time = view.getUint8(tfdt.body) === 1 ? Number(view.getBigUint64(tfdt.body + 4)) : view.getUint32(tfdt.body + 4);
    let data = moof.end + 8;
    for (const trun of boxes(bytes, traf!.body, traf!.end)) {
      if (trun.type !== 'trun') continue;
      const flags = view.getUint32(trun.body) & 0xffffff, count = view.getUint32(trun.body + 4);
      let entry = trun.body + 8;
      if (flags & 1) { data = moof.start + view.getInt32(entry); entry += 4; }
      if (flags & 4) entry += 4;
      for (let i = 0; i < count; i++) {
        let sampleDuration = duration, sampleSize = size;
        if (flags & 0x100) { sampleDuration = view.getUint32(entry); entry += 4; }
        if (flags & 0x200) { sampleSize = view.getUint32(entry); entry += 4; }
        if (flags & 0x400) entry += 4;
        if (flags & 0x800) entry += 4;
        if (data < 0 || data + sampleSize > bytes.length) throw new Error('truncated MP4 fragment');
        packets.push({ time: time / scale - TIMELINE_OFFSET, data: bytes.subarray(data, data + sampleSize) });
        data += sampleSize; time += sampleDuration;
      }
    }
  }
  return packets;
}

const u16 = (value: number) => [value >>> 8 & 255, value & 255];
const u32 = (value: number) => [...u16(value >>> 16), ...u16(value)];
const ascii = (text: string) => [...text].map(letter => letter.charCodeAt(0));
const box = (type: string, ...body: number[][]): number[] => { const content = body.flat(); return [...u32(content.length + 8), ...ascii(type), ...content]; };
const full = (type: string, version: number, flags: number, ...body: number[][]) => box(type, u32(version << 24 | flags), ...body);
const zeros = (count: number) => new Array<number>(count).fill(0);
const MATRIX = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000].flatMap(u32);

export interface FlacFormat { channels: number; rate: number; /** The 34 STREAMINFO bytes. */ info: Uint8Array }

function initialization({ channels, rate, info }: FlacFormat): number[] {
  // Frame sizes, total samples and MD5 describe one window, not the track: unknown is valid,
  // and a constant header keeps every window in the same decoder configuration.
  const header = [...info];
  header.fill(0, 4, 10); header[13] &= 0xf0; header.fill(0, 14, 34);
  const entry = box('fLaC', zeros(6), u16(1), zeros(8), u16(channels), u16(16), zeros(4), rate < 65536 ? [...u16(rate), 0, 0] : zeros(4),
    full('dfLa', 0, 0, [0x80, 0, 0, 34], header));
  return [
    ...box('ftyp', ascii('iso5'), u32(512), ascii('iso5iso6mp41')),
    ...box('moov',
      full('mvhd', 0, 0, zeros(8), u32(1000), u32(0), u32(0x10000), u16(0x100), zeros(10), MATRIX, zeros(24), u32(2)),
      box('trak',
        full('tkhd', 0, 3, zeros(8), u32(1), zeros(8), zeros(8), zeros(4), u16(0x100), zeros(2), MATRIX, zeros(8)),
        box('mdia',
          full('mdhd', 0, 0, zeros(8), u32(rate), u32(0), u16(0x55c4), zeros(2)),
          full('hdlr', 0, 0, zeros(4), ascii('soun'), zeros(12), [0]),
          box('minf', full('smhd', 0, 0, zeros(4)), box('dinf', full('dref', 0, 0, u32(1), full('url ', 0, 1))),
            box('stbl', full('stsd', 0, 0, u32(1), entry), full('stts', 0, 0, u32(0)), full('stsc', 0, 0, u32(0)),
              full('stsz', 0, 0, zeros(8)), full('stco', 0, 0, u32(0)))))),
      box('mvex', full('trex', 0, 0, u32(1), u32(1), zeros(12))))
  ];
}

/** A self-contained segment: FLAC frames from `start`, in samples at the track's rate. */
export function writeFlac(format: FlacFormat, start: number, frames: { data: Uint8Array; duration: number }[]): Uint8Array<ArrayBuffer> {
  const head = initialization(format);
  const entries = frames.flatMap(frame => [...u32(frame.duration), ...u32(frame.data.length)]);
  const fragment = (offset: number) => box('moof', full('mfhd', 0, 0, u32(1)),
    box('traf', full('tfhd', 0, 0x20000, u32(1)), full('tfdt', 1, 0, u32(Math.floor(start / 2 ** 32)), u32(start % 2 ** 32)),
      full('trun', 0, 0x301, u32(frames.length), u32(offset), entries)));
  const moof = fragment(fragment(0).length + 8);
  const size = frames.reduce((total, frame) => total + frame.data.length, 0);
  const prefix = [...head, ...moof, ...u32(size + 8), ...ascii('mdat')];
  const out = new Uint8Array(prefix.length + size);
  out.set(prefix);
  let at = prefix.length;
  for (const frame of frames) { out.set(frame.data, at); at += frame.data.length; }
  return out;
}
