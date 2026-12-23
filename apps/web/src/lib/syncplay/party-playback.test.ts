import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Player } from '../player/types';
import { PartyPlayback, STALL_MS } from './party-playback.svelte';
import type { SyncPartyClient } from './sync-client.svelte';
import { calculateTargetPosition } from './sync-math';
import type { PartyState } from './types';

/** A film playing in simulated time, on a connection that takes `delay` ms to serve a new position. */
class Screen {
  position = 0; duration = 7200; paused = true; speed = 1; delay = 0; stuck = false; reserve = 60;
  busy = false; refuse: Error | null = null; seeks: number[] = []; loadingUntil = 0;
  player = {
    state: () => ({ position: this.position, duration: this.duration, paused: this.paused, volume: 1, speed: this.speed }),
    seek: (to: number) => { this.seeks.push(to); this.position = to; this.loadingUntil = Date.now() + this.delay; },
    pause: () => { this.paused = true; },
    play: vi.fn(async () => { if (this.refuse) throw this.refuse; this.paused = false; }),
    setSpeed: (speed: number) => { this.speed = speed; }
  } as unknown as Player;
}

let screen: Screen, playback: PartyPlayback, problems: string[];
const party = { state: 'paused' as PartyState, position: 0, positionUpdatedServerMs: 0 };
const client = {
  party: party as typeof party | null, connected: true, setReady: vi.fn(), setBuffering: vi.fn(),
  getCurrentServerEpochMs: () => Date.now(),
  getComputedPartyPosition: () => calculateTargetPosition(party.state, party.position, party.positionUpdatedServerMs, Date.now())
};
const group = (state: PartyState, position: number, inMs = 0) => { Object.assign(party, { state, position, positionUpdatedServerMs: Date.now() + inMs }); return playback.apply(); };
/** Time passes: the film advances, four updates a second as a browser sends them. */
async function pass(ms: number) {
  for (let elapsed = 0; elapsed < ms; elapsed += 250) {
    await vi.advanceTimersByTimeAsync(250);
    if (screen.paused || screen.stuck || Date.now() < screen.loadingUntil) continue;
    screen.position += 0.25 * screen.speed;
    playback.tick();
  }
}
const gap = () => screen.position - client.getComputedPartyPosition();

beforeEach(() => {
  vi.useFakeTimers(); vi.setSystemTime(1_000_000);
  client.setReady.mockClear(); client.setBuffering.mockClear();
  Object.assign(party, { state: 'paused', position: 0, positionUpdatedServerMs: 0 });
  screen = new Screen(); problems = [];
  playback = new PartyPlayback(client as unknown as SyncPartyClient, {
    player: () => screen.player, busy: () => screen.busy, stalled: () => screen.stuck, ahead: () => screen.reserve,
    onProblem: message => problems.push(message)
  });
});
afterEach(() => { playback.destroy(); vi.useRealTimers(); });

it('applies an authoritative seek, start and pause directly to the player', async () => {
  await group('playing', 50);
  expect(screen.seeks).toEqual([50]);
  expect(screen.paused).toBe(false);
  await group('paused', 55);
  expect(screen.paused).toBe(true);
  expect(screen.position).toBe(55);
});

it('absorbs a small gap by speed alone, then goes back to normal speed', async () => {
  await group('playing', 50);
  screen.position -= 0.8;
  await pass(1000);
  expect(screen.speed).toBe(1.05);
  await pass(20_000);
  expect(Math.abs(gap())).toBeLessThan(0.1);
  expect(screen.speed).toBe(1);
  expect(screen.seeks).toHaveLength(1);
});

it('does not jump again and again on a source slow to serve a new position', async () => {
  screen.delay = 3500;
  await group('playing', 100);
  await pass(60_000);
  expect(screen.seeks.length).toBeLessThanOrEqual(3);
  expect(Math.abs(gap())).toBeLessThan(0.3);
});

it('ignores hiccups, reports a real stall once, and comes back with a reserve', async () => {
  await group('playing', 10);
  screen.stuck = true; playback.stalled();
  await vi.advanceTimersByTimeAsync(STALL_MS - 100);
  screen.stuck = false; playback.ready();
  await vi.advanceTimersByTimeAsync(2000);
  expect(client.setBuffering).not.toHaveBeenCalled();

  screen.stuck = true; screen.reserve = 0; playback.stalled(); playback.stalled();
  await vi.advanceTimersByTimeAsync(STALL_MS);
  expect(client.setBuffering.mock.calls).toEqual([[true, screen.position]]);
  // A first image is not enough: playing it would stall at once.
  screen.stuck = false; screen.reserve = 1; playback.ready();
  expect(client.setBuffering).toHaveBeenCalledTimes(1);
  screen.reserve = 5;
  await vi.advanceTimersByTimeAsync(600);
  expect(client.setBuffering).toHaveBeenLastCalledWith(false, expect.any(Number));
  expect(client.setBuffering).toHaveBeenCalledTimes(2);
});

it('waits for the viewer when the browser refuses to start or something else paused the film', async () => {
  screen.refuse = new DOMException('gesture', 'NotAllowedError');
  await group('playing', 10);
  expect(playback.detached).toBe('blocked');
  await pass(10_000);
  expect(screen.player.play).toHaveBeenCalledTimes(1);
  screen.refuse = null;
  playback.rejoin();
  await pass(1000);
  expect(playback.detached).toBeNull();
  expect(Math.abs(gap())).toBeLessThan(0.3);

  screen.paused = true;
  await vi.advanceTimersByTimeAsync(2000);
  expect(playback.detached).toBe('paused');
  await group('paused', 30);
  expect(playback.detached).toBeNull();
  expect(problems).toEqual([]);
});

it('keeps the last command received while a track was loading', async () => {
  await group('playing', 10);
  screen.busy = true;
  await group('paused', 42);
  expect(screen.paused).toBe(false);
  screen.busy = false;
  playback.tick();
  expect(screen.paused).toBe(true);
  expect(screen.position).toBe(42);
});

it('does not start before the countdown nor after the end of the film', async () => {
  await group('playing', 10, 3000);
  expect(screen.paused).toBe(true);
  screen.duration = 100; screen.position = 100;
  await group('playing', 99);
  await vi.advanceTimersByTimeAsync(5000);
  const plays = vi.mocked(screen.player.play).mock.calls.length;
  await playback.apply();
  expect(screen.player.play).toHaveBeenCalledTimes(plays);
  expect(playback.goal()).toMatchObject({ playing: false, over: true, position: 100 });
});

it('starts at the end of the countdown even if nothing announces it', async () => {
  await group('playing', 10, 3000);
  await vi.advanceTimersByTimeAsync(2900);
  expect(screen.paused).toBe(true);
  await pass(1000);
  expect(screen.paused).toBe(false);
  expect(Math.abs(gap())).toBeLessThan(0.6);
  expect(playback.detached).toBeNull();
});
