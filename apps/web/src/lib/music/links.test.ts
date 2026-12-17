import { describe, expect, it } from 'vitest';
import { albumPath, artistPath, clock, musicPath, pageArtist } from './links';

describe('music links', () => {
  it('opens the albums by default and keeps names intact in addresses', () => {
    expect(musicPath()).toBe('music/');
    expect(musicPath({ view: 'albums' })).toBe('music/');
    const params = new URLSearchParams(albumPath({ album: 'Rock & Roll #1?', artist: 'AC/DC', albumArtist: '' }, 'lib').split('?')[1]);
    expect([params.get('album'), params.get('artist'), params.get('library')]).toEqual(['Rock & Roll #1?', 'AC/DC', 'lib']);
  });
  it('leads to the album artist of a featuring, and to the performer of a compilation', () => {
    expect(pageArtist({ artist: 'Daft Punk feat. Pharrell', albumArtist: 'Daft Punk' })).toBe('Daft Punk');
    expect(pageArtist({ artist: 'Air', albumArtist: 'Various Artists' })).toBe('Air');
    expect(pageArtist({ artist: 'Air' })).toBe('Air');
    expect(artistPath({ artist: 'Air', albumArtist: 'Air' })).toBe('music/?artist=Air');
  });
  it('formats durations', () => {
    expect([clock(187), clock(3765), clock(null), clock(NaN)]).toEqual(['3:07', '1:02:45', '0:00', '0:00']);
  });
});
