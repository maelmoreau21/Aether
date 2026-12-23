import { request, type CatalogPage, type Work } from './api';

type Seen = { watched: boolean };

/** Films in the order they came out: the exact date when known, else the year; undated ones last. */
export function releaseOrder(films: Work[]): Work[] {
  const key = (film: Work) => film.premiered?.trim() || (film.year ? String(film.year) : '9999');
  return films
    .map((film, index) => ({ film, index, key: key(film) }))
    .sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : a.index - b.index))
    .map(entry => entry.film);
}

/**
 * The film to watch next: the first unwatched one after the last film watched, so that starting a
 * saga in the middle does not send back to its beginning; else any unwatched one. `null` once all
 * are watched.
 */
export function nextFilm(films: Work[], history: ReadonlyMap<string, Seen>): Work | null {
  const watched = (film: Work) => history.get(film.id)?.watched === true;
  const last = films.map(watched).lastIndexOf(true);
  return films.slice(last + 1).find(film => !watched(film)) ?? films.find(film => !watched(film)) ?? null;
}

/** Films of a saga the account can see, in release order. */
export async function loadCollection(id: string, signal: AbortSignal): Promise<Work[]> {
  const params = new URLSearchParams({ collection: id, kind: 'film', sort: 'year-asc', limit: '100', count: 'false' });
  const page = await request<CatalogPage>(`/api/v1/catalog?${params}`, signal);
  return releaseOrder(page.items);
}
