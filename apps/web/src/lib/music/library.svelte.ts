// The Maps and Sets below are plain bookkeeping that no template reads; what is displayed is `$state`.
/* eslint-disable svelte/prefer-svelte-reactivity */
import { onSessionGenerationChange } from '../auth/session';
import { musicQueue, type MusicTrack } from './queue';

export interface LibraryTrack extends MusicTrack { albumArtist: string; trackNumber?: number | null; discNumber?: number | null; edited?: boolean }
export interface Album { album: string; albumArtist: string; trackCount: number; totalDuration: number; coverUrl: string | null }
export interface Artist { artist: string; albumCount: number; trackCount: number; imageUrl?: string | null }
interface Items { tracks: LibraryTrack; albums: Album; artists: Artist }
type Kind = keyof Items;
export interface MusicFilter { library?: string; q?: string; album?: string; artist?: string; favorite?: 'true'; /** Draws a random order, the same for every page. */ seed?: string }
interface Page<T> { items: T[]; total: number; /** The server is still looking for pictures of artists. */ picturesPending?: boolean }

const ENDPOINT: Record<Kind, string> = { tracks: '/api/v1/music', albums: '/api/v1/music/albums', artists: '/api/v1/music/artists' };
/** The player queue holds 500 titles: loading more to play them would be wasted. */
const QUEUE_LIMIT = 500;
const FRESH_MS = 60_000;
/** Pictures of artists arrive over a few seconds to a few minutes, the first time. */
const PICTURE_CHECKS = 40;

export const itemKey = (item: LibraryTrack | Album | Artist): string =>
  'id' in item ? item.id : 'album' in item ? JSON.stringify([item.albumArtist, item.album]) : item.artist;

async function fetchPage<K extends Kind>(kind: K, filter: MusicFilter, offset: number, limit: number): Promise<Page<Items[K]>> {
  const params = new URLSearchParams({ offset: String(offset), limit: String(limit) });
  for (const [name, value] of Object.entries(filter)) if (value) params.set(name, value);
  const response = await fetch(`${ENDPOINT[kind]}?${params}`, { signal: AbortSignal.timeout(15_000) });
  if (!response.ok) throw new Error(String(response.status));
  return response.json();
}

/** A list of the library, loaded page by page and kept so that going back shows it at once. */
export class MusicList<K extends Kind> {
  items = $state.raw<Items[K][]>([]);
  total = $state(0);
  ready = $state(false);
  loading = $state(false);
  failed = $state(false);
  #loadedAt = 0;
  #pending: Promise<void> | undefined;

  constructor(readonly kind: K, readonly filter: MusicFilter, readonly limit: number) {}

  get complete() { return this.ready && this.items.length >= this.total; }

  /** Loads the first page, or refreshes it when it is old. A longer list is kept as is: the reader is inside it. */
  ensure() {
    if (this.ready && this.#loadedAt && (this.items.length > this.limit || Date.now() - this.#loadedAt < FRESH_MS)) return this.#pending ?? Promise.resolve();
    return this.#load(0);
  }

  /** Loads again at the next visit; the rows on screen stay until then. */
  expire() { this.#loadedAt = 0; }

  more() { return this.complete ? Promise.resolve() : this.#load(this.items.length); }

  /** Everything the player can hold. */
  async all(): Promise<Items[K][]> {
    await this.ensure();
    while (!this.failed && !this.complete && this.items.length < QUEUE_LIMIT) {
      const before = this.items.length;
      await this.more();
      if (this.items.length === before) break;
    }
    return this.items;
  }

  #load(offset: number): Promise<void> {
    if (this.#pending) return this.#pending;
    this.loading = true;
    this.failed = false;
    this.#pending = fetchPage(this.kind, this.filter, offset, this.limit).then(page => {
      // A scan running between two pages can shift them: never show an item twice.
      const seen = new Set(offset ? this.items.map(itemKey) : []);
      const added = page.items.filter(item => !seen.has(itemKey(item)) && seen.add(itemKey(item)));
      this.items = offset ? [...this.items, ...added] : added;
      this.total = added.length || !offset ? page.total : this.items.length;
      this.ready = true;
      this.#loadedAt = Date.now();
      if (page.picturesPending) this.#awaitPictures();
    }).catch(() => { this.failed = true; }).finally(() => { this.loading = false; this.#pending = undefined; });
    return this.#pending;
  }

  /** Shows the corrected title in place, or drops it from the album or artist it has left. */
  correct(track: LibraryTrack) {
    if (this.kind !== 'tracks') return;
    const { album, artist } = this.filter;
    const belongs = (!album || track.album === album) && (!artist || (track.albumArtist || track.artist) === artist);
    const items = this.items as LibraryTrack[];
    this.items = (belongs ? items.map(item => item.id === track.id ? track : item) : items.filter(item => item.id !== track.id)) as Items[K][];
  }

  #checking = false;
  #awaitPictures(checks = PICTURE_CHECKS) {
    if (this.#checking || !checks) return;
    this.#checking = true;
    setTimeout(() => {
      const missing = (this.items as Artist[]).flatMap((artist, index) => artist.imageUrl ? [] : [Math.floor(index / this.limit) * this.limit]);
      void Promise.all([...new Set(missing)].map(offset => fetchPage(this.kind, this.filter, offset, this.limit))).then(pages => {
        const found = new Map(pages.flatMap(page => page.items as Artist[]).map(artist => [artist.artist, artist.imageUrl]));
        this.items = (this.items as Artist[]).map(artist => artist.imageUrl ? artist : { ...artist, imageUrl: found.get(artist.artist) }) as Items[K][];
        this.#checking = false;
        if (pages.some(page => page.picturesPending)) this.#awaitPictures(checks - 1);
      }).catch(() => { this.#checking = false; });
    }, 3000);
  }
}

/** Every visit draws the library in another order; going back finds the same one. */
let seed = $state(draw());
function draw() { return crypto.randomUUID(); }
export const visitSeed = () => seed;
export function drawAgain() { seed = draw(); }

const lists = new Map<string, MusicList<Kind>>();
let edition = $state(0);
onSessionGenerationChange(() => lists.clear());

export function musicList<K extends Kind>(kind: K, filter: MusicFilter, limit = 100): MusicList<K> {
  const key = JSON.stringify([edition, kind, limit, filter.library ?? '', filter.q ?? '', filter.album ?? '', filter.artist ?? '', filter.favorite ?? '', filter.seed ?? '']);
  let list = lists.get(key) as MusicList<K> | undefined;
  if (list) lists.delete(key);
  else list = new MusicList(kind, filter, limit);
  lists.set(key, list as unknown as MusicList<Kind>);
  if (lists.size > 60) lists.delete(lists.keys().next().value!);
  return list;
}

/** Forgets every list: an album or an artist has changed. */
export function reloadMusic() { lists.clear(); edition += 1; }
/** The favourites on screen keep their rows, so that a heart can be put back. */
export function expireFavorites() { for (const list of lists.values()) if (list.filter.favorite) list.expire(); }

/** A corrected title replaces its former self everywhere, the player included; the sound goes on. */
export function correctTrack(track: LibraryTrack) {
  for (const [key, list] of lists) { if (list.kind === 'tracks') list.correct(track); else lists.delete(key); }
  musicQueue.update(queue => ({ ...queue, tracks: queue.tracks.map(item => item.id === track.id ? track : item) }));
}
export async function trackDetail(id: string): Promise<LibraryTrack> {
  const response = await fetch(`/api/v1/music/tracks/${encodeURIComponent(id)}`, { cache: 'no-store', signal: AbortSignal.timeout(15_000) });
  if (!response.ok) throw new Error(String(response.status));
  return response.json();
}

/** Titles of an album or an artist, to play them straight from a cover. */
export const selectionTracks = (filter: MusicFilter) => musicList('tracks', filter, 200).all();

/** Titles drawn from the whole library, not only from the pages already on screen. */
export async function randomTracks(library: string | undefined, total: number): Promise<LibraryTrack[]> {
  if (total <= QUEUE_LIMIT) return musicList('tracks', { library }, 200).all();
  const blocks = await Promise.all(Array.from({ length: 10 }, () =>
    fetchPage('tracks', { library }, Math.floor(Math.random() * (total - 50)), 50)));
  return [...new Map(blocks.flatMap(block => block.items).map(track => [track.id, track])).values()];
}

/** Calls back when the node comes near the screen. */
export function whenNear(node: HTMLElement, callback: () => void) {
  const observer = new IntersectionObserver(entries => { if (entries.some(entry => entry.isIntersecting)) callback(); }, { rootMargin: '900px 0px' });
  observer.observe(node);
  return { destroy: () => observer.disconnect() };
}
