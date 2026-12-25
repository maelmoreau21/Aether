import { afterEach, describe, expect, it, vi } from 'vitest';
import { missingFrom, onlineServices, searchOnline } from './online';
import { soundUrl } from './queue';

const answer = (body: unknown, status = 200) => vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify(body), { status })));
const item = { id: 'abc', title: 'Loin', artist: 'Someone', album: '', duration: 200, contentUrl: '/api/v1/music/online/audius/abc/content', coverUrl: null, pageUrl: 'https://example.org/abc' };
afterEach(() => vi.unstubAllGlobals());

describe('online titles', () => {
  it('play through the Core, under an id that cannot be one of the library', async () => {
    answer({ providers: [{ id: 'audius', name: 'Audius', failed: false, items: [item] }] });
    const [service] = await searchOnline('loin d’ici', new AbortController().signal);
    expect(vi.mocked(fetch).mock.calls[0][0]).toBe('/api/v1/music/online?q=loin+d%E2%80%99ici');
    expect(service.tracks[0]).toMatchObject({ id: 'online:audius:abc', title: 'Loin', online: { service: 'Audius', pageUrl: 'https://example.org/abc' } });
    expect(soundUrl(service.tracks[0])).toBe(item.contentUrl);
    expect(soundUrl({ ...service.tracks[0], id: 'a/b', online: undefined })).toBe('/api/v1/music/tracks/a%2Fb/content');
    expect(onlineServices()).toEqual(['Audius']);
  });
  it('are none without a service or when the server refuses, and are asked for again', async () => {
    for (const [body, status] of [[{ providers: [] }, 200], [{}, 403]] as const) {
      answer(body, status);
      expect(await searchOnline('loin', new AbortController().signal)).toEqual([]);
      expect(onlineServices()).toEqual([]);
    }
    // An administrator has just enabled one: the next search finds it.
    answer({ providers: [{ id: 'audius', name: 'Audius', failed: false, items: [item] }] });
    expect(await searchOnline('loin', new AbortController().signal)).toHaveLength(1);
    answer({}, 500);
    await expect(searchOnline('loin', new AbortController().signal)).rejects.toThrow('500');
  });
  it('leave out what the library already shows', () => {
    const local = [{ title: 'Été 90', artist: 'Someone' }];
    expect(missingFrom(local, [{ title: 'ete 90', artist: 'SOMEONE' }, { title: 'Été 90 (Remix)', artist: 'Someone' }, { title: 'Été 90', artist: 'Other' }]).map(track => track.title + track.artist))
      .toEqual(['Été 90 (Remix)Someone', 'Été 90Other']);
  });
});
