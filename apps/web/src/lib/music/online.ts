import { onSessionGenerationChange } from '../auth/session';
import type { LibraryTrack } from './library.svelte';

/** An online service and the titles it knows, ready for the player. */
export interface OnlineService { id: string; name: string; failed: boolean; tracks: LibraryTrack[] }
interface Answer { providers: { id: string; name: string; failed: boolean; items: { id: string; title: string; artist: string; album: string; duration: number | null; contentUrl: string; coverUrl: string | null; pageUrl: string | null }[] }[] }

/** Services of the last answer: they name what is being searched. Unknown before the first one. */
let known: string[] | undefined;
onSessionGenerationChange(() => { known = undefined; });

export const onlineServices = (): string[] | undefined => known;

export async function searchOnline(q: string, signal: AbortSignal): Promise<OnlineService[]> {
  const response = await fetch(`/api/v1/music/online?${new URLSearchParams({ q })}`, { signal: AbortSignal.any([signal, AbortSignal.timeout(20_000)]) });
  if (response.status === 403 || response.status === 404) { known = []; return []; }
  if (!response.ok) throw new Error(String(response.status));
  const { providers } = await response.json() as Answer;
  known = providers.map(provider => provider.name);
  return providers.map(({ id, name, failed, items }) => ({
    id, name, failed,
    tracks: items.map(({ contentUrl, pageUrl, ...item }) => ({
      ...item, id: `online:${id}:${item.id}`, albumArtist: '', codec: '', mime: '', online: { service: name, contentUrl, pageUrl }
    }))
  }));
}

const plain = (text: string) => text.normalize('NFKD').toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
const identity = (track: { title: string; artist: string }) => `${plain(track.artist)}/${plain(track.title)}`;
/** Titles the library does not already show. */
export function missingFrom<T extends { title: string; artist: string }>(local: readonly { title: string; artist: string }[], tracks: readonly T[]): T[] {
  const owned = new Set(local.map(identity));
  return tracks.filter(track => !owned.has(identity(track)));
}
