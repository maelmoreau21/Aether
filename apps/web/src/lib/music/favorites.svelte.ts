import { get } from 'svelte/store';
import { SvelteMap } from 'svelte/reactivity';
import { onSessionGenerationChange, session } from '../auth/session';
import { expireFavorites } from './library.svelte';

interface Loved { id: string; favorite?: boolean }

/** Hearts changed since the titles were loaded: lists and queue keep the copy they were given. */
const changed = new SvelteMap<string, boolean>();
onSessionGenerationChange(() => changed.clear());

export const isFavorite = (track: Loved): boolean => changed.get(track.id) ?? track.favorite ?? false;

/** The heart answers at once and goes back if the server refuses. */
export async function toggleFavorite(track: Loved): Promise<void> {
  const before = isFavorite(track);
  changed.set(track.id, !before);
  try {
    const response = await fetch(`/api/v1/music/tracks/${encodeURIComponent(track.id)}/favorite`, {
      method: before ? 'DELETE' : 'PUT', headers: { 'x-csrf-token': get(session)?.csrfToken ?? '' }, signal: AbortSignal.timeout(10_000)
    });
    if (!response.ok) throw new Error(String(response.status));
    expireFavorites();
  } catch { changed.set(track.id, before); }
}
