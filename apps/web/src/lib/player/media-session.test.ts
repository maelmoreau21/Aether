import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ownMusicSession, setHandlers, VideoSession, whenMusicOwns } from './media-session';

type Handler = MediaSessionActionHandler | null;
const handlers = new Map<string, Handler>();
const system = {
  metadata: null as unknown, playbackState: 'none',
  setActionHandler: (action: string, handler: Handler) => {
    if (action === 'stop') throw new TypeError('unsupported');
    handlers.set(action, handler);
  },
  setPositionState: vi.fn()
};

beforeEach(() => {
  handlers.clear(); system.metadata = null; system.playbackState = 'none'; system.setPositionState.mockClear();
  vi.stubGlobal('navigator', { mediaSession: system });
  vi.stubGlobal('MediaMetadata', class { constructor(public init: { title: string }) {} });
});
afterEach(() => vi.unstubAllGlobals());

it('gives the controls to the video, then back to the music', () => {
  const musicPlay = vi.fn(), videoPlay = vi.fn(), metadata = vi.fn();
  const release = ownMusicSession(() => setHandlers({ play: musicPlay, nexttrack: musicPlay }));
  expect(handlers.get('play')).toBe(musicPlay);

  const video = new VideoSession();
  // One refused action does not prevent the others.
  video.describe('Dune', '', { stop: videoPlay, play: videoPlay });
  expect(handlers.get('play')).toBe(videoPlay);
  expect(handlers.get('nexttrack')).toBeNull();
  whenMusicOwns(metadata);
  expect(metadata).not.toHaveBeenCalled();

  video.release();
  expect(handlers.get('play')).toBe(musicPlay);
  whenMusicOwns(metadata);
  expect(metadata).toHaveBeenCalledOnce();
  release();
  expect(handlers.get('play')).toBeNull();
});

it('leaves the video alone when the music player goes away', () => {
  const play = vi.fn();
  const release = ownMusicSession(() => {});
  const video = new VideoSession();
  video.describe('Dune', '', { play });
  release();
  expect(handlers.get('play')).toBe(play);
  video.release();
  expect(handlers.get('play')).toBeNull();
});

it('only sends real changes of position, bounded by the duration', () => {
  const video = new VideoSession();
  const at = (position: number, now: number, paused = false, duration = 100) => video.update({ position, duration, paused, speed: 1 }, now);
  at(0, 0); at(0.25, 250); at(5, 5000);
  expect(system.setPositionState).toHaveBeenCalledTimes(1);
  at(50, 5250);
  at(50, 5500, true);
  expect(system.setPositionState).toHaveBeenCalledTimes(3);
  expect(system.playbackState).toBe('paused');
  at(101, 6000);
  expect(system.setPositionState).toHaveBeenLastCalledWith({ duration: 100, playbackRate: 1, position: 100 });
  at(0, 7000, true, 0);
  expect(system.setPositionState).toHaveBeenCalledTimes(4);
  video.release();
});

it('does nothing in a browser without media controls', () => {
  vi.stubGlobal('navigator', {});
  const video = new VideoSession();
  video.describe('Dune', '', { play: null });
  video.update({ position: 1, duration: 2, paused: false, speed: 1 });
  expect(() => video.release()).not.toThrow();
});
