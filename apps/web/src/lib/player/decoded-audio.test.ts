import { afterEach, describe, expect, it, vi } from 'vitest';
import { withClientAudio } from './decoded-audio';
import type { Media, Source } from './types';

const track = (index: number, codec_name: string, isDefault = 0) => ({ index, codec_type: 'audio', codec_name, channels: 6, disposition: { default: isDefault } });
const original: Source = { id: 'a', audioTrackId: 'internal-default', language: 'und', url: '/content', mime: 'video/x-matroska', tracks: [{ index: 0, codec_type: 'video', codec_name: 'h264' }, track(1, 'eac3', 1)] };
const media: Media = { id: 'a', title: 'Film', sources: [original], subtitles: [], clientAudio: { url: '/prepared/packets-', durationSeconds: 5400 } };
const supported = (value = true) => {
  vi.stubGlobal('MediaSource', { isTypeSupported: (mime: string) => value && mime.includes('flac') });
  vi.stubGlobal('Worker', class {});
};

describe('choosing the device decoder', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('decodes the default track the browser refuses, without any server transcoding', () => {
    supported();
    const source = withClientAudio(media, original, () => '');
    expect(source).toMatchObject({ clientAudio: 'eac3', audioSegmentUrl: '/prepared/packets-1-chunk-', audioSegmentMode: 'absolute', durationSeconds: 5400, url: '/content' });
    expect(withClientAudio(media, source, () => '')).toBe(source);
  });

  it('leaves the track to a browser that plays it, unless it proved silent', () => {
    supported();
    expect(withClientAudio(media, original, () => 'probably')).toBe(original);
    expect(withClientAudio(media, original, () => 'probably', true).clientAudio).toBe('eac3');
  });

  it('reaches the other embedded tracks', () => {
    supported();
    const second: Source = { ...original, id: 'b', audioTrackId: 'internal-2', tracks: [track(2, 'truehd')], transcodeOnly: true };
    expect(withClientAudio({ ...media, sources: [original, second] }, second, () => 'probably')).toMatchObject({ clientAudio: 'truehd', audioSegmentUrl: '/prepared/packets-2-chunk-' });
  });

  it('changes nothing without the server packets, a known codec or the browser features', () => {
    supported();
    expect(withClientAudio({ ...media, clientAudio: null }, original, () => '')).toBe(original);
    const aac = { ...original, tracks: [track(1, 'aac', 1)] };
    expect(withClientAudio({ ...media, sources: [aac] }, aac, () => '')).toBe(aac);
    const external = { ...original, audioTrackId: 'external-0', externalAudioUrl: '/audio' };
    expect(withClientAudio(media, external, () => '')).toBe(external);
    supported(false);
    expect(withClientAudio(media, original, () => '')).toBe(original);
  });
});
