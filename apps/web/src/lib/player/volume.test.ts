import { afterEach, expect, it, vi } from 'vitest';
import { rememberedVolume, rememberVolume } from './volume';

afterEach(() => vi.unstubAllGlobals());

it('remembers the volume, never silence, and survives a broken storage', () => {
  const values = new Map<string, string>();
  vi.stubGlobal('localStorage', { getItem: (key: string) => values.get(key) ?? null, setItem: (key: string, value: string) => values.set(key, value) });
  expect(rememberedVolume()).toBe(1);
  rememberVolume(0.35);
  rememberVolume(0);
  rememberVolume(NaN);
  expect(rememberedVolume()).toBe(0.35);
  for (const key of values.keys()) for (const broken of ['abc', '-1', '7', '']) { values.set(key, broken); expect(rememberedVolume()).toBe(1); }
  vi.stubGlobal('localStorage', { getItem: () => { throw new Error('denied'); }, setItem: () => { throw new Error('denied'); } });
  rememberVolume(0.5);
  expect(rememberedVolume()).toBe(1);
});
