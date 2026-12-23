import { expect, it } from 'vitest';
import type { Work } from './api';
import { nextFilm, releaseOrder } from './collection';

const film = (id: string, year?: number, premiered?: string) => ({ id, year, premiered }) as Work;
const ids = (films: Work[]) => films.map(item => item.id);
const seen = (...watched: string[]) => new Map(watched.map(id => [id, { watched: true }]));

it('orders a saga by release date, then year, undated films last', () => {
  expect(ids(releaseOrder([film('undated'), film('b', 2003, '2003-12-17'), film('a', 2003, '2003-05-15'), film('first', 2001)])))
    .toEqual(['first', 'a', 'b', 'undated']);
});

it('continues after the last film watched, then comes back to the skipped ones', () => {
  const saga = [film('1'), film('2'), film('3')];
  expect(nextFilm(saga, new Map())?.id).toBe('1');
  expect(nextFilm(saga, seen('1'))?.id).toBe('2');
  expect(nextFilm(saga, seen('2'))?.id).toBe('3');
  expect(nextFilm(saga, seen('2', '3'))?.id).toBe('1');
  expect(nextFilm(saga, seen('1', '2', '3'))).toBeNull();
  expect(nextFilm(saga, new Map([['1', { watched: false }]]))?.id).toBe('1');
});
