/** Addresses of the music pages, relative to the application (pass them to `resolve`). */
interface Credited { artist?: string; album?: string; albumArtist?: string }

/** `resolve` knows the route and its query string. */
export type MusicPath = 'music/' | `music/?${string}`;
export type MusicView = 'albums' | 'artists' | 'tracks' | 'favorites';

export function musicPath(params: { view?: MusicView; artist?: string; album?: string; library?: string; q?: string } = {}): MusicPath {
  const query = new URLSearchParams();
  if (params.view && params.view !== 'albums') query.set('view', params.view);
  if (params.album) query.set('album', params.album);
  if (params.artist) query.set('artist', params.artist);
  if (params.q) query.set('q', params.q);
  if (params.library) query.set('library', params.library);
  const text = query.toString();
  return text ? `music/?${text}` : 'music/';
}

/**
 * The artist whose page a track leads to. Albums are filed under the album artist, so "Artist feat. Guest"
 * leads to "Artist"; on a compilation the performer is kept rather than "Various artists".
 */
export function pageArtist(track: Credited): string {
  const artist = track.artist?.trim() ?? '';
  const owner = track.albumArtist?.trim() ?? '';
  if (!owner || !artist) return owner || artist;
  return artist.toLowerCase().includes(owner.toLowerCase()) ? owner : artist;
}

export const artistPath = (track: Credited, library?: string) => musicPath({ artist: pageArtist(track), library });
export const albumPath = (track: Credited, library?: string) =>
  musicPath({ album: track.album, artist: track.albumArtist || track.artist, library });

/** `3:07`, or `1:02:45` for long recordings. */
export function clock(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds)) return '0:00';
  const total = Math.max(0, Math.floor(seconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const rest = String(total % 60).padStart(2, '0');
  return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${rest}` : `${minutes}:${rest}`;
}
