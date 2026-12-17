import { describe, expect, it } from 'vitest';

const sources = import.meta.glob('/src/**/*.{svelte,css}', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;

describe('backdrop-filter', () => {
  // Lightning CSS keeps only the last of the two spellings, so a hand-written prefix removes the blur from Chrome
  // and Firefox. Given the standard property alone, it adds the prefix Safari needs by itself.
  it('is never prefixed by hand', () => {
    expect(sources['/src/lib/styles/tokens.css']).toContain('backdrop-filter:');
    expect(Object.keys(sources).filter(path => sources[path].includes('-webkit-backdrop-filter'))).toEqual([]);
  });
});
