import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SyncPartyClient } from './sync-client.svelte';
import type { PartyStatePayload, ServerMessage } from './types';

class FakeSocket {
  static OPEN = 1;
  static sockets: FakeSocket[] = [];
  readyState = 1;
  onopen?: () => void;
  onmessage?: (event: { data: string }) => void;
  onclose?: (() => void) | null;
  onerror?: () => void;
  send = vi.fn();
  close = vi.fn();
  constructor() { FakeSocket.sockets.push(this); }
  receive(msg: ServerMessage) { this.onmessage?.({ data: JSON.stringify(msg) }); }
}

const party: PartyStatePayload = {
  id: 'p', name: 'Room', hostUserId: 'host', hostName: 'Host', mediaId: 'm',
  mediaTitle: 'Movie', controlMode: 'host_only', state: 'paused', position: 20,
  positionUpdatedServerMs: 100_000, isLocked: false, waitForBuffering: true, createdAt: 100
};

describe('SyncPlay browser protocol and playback', () => {
  const clients: SyncPartyClient[] = [];
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(100_000);
    FakeSocket.sockets = [];
    vi.stubGlobal('window', { location: { protocol: 'http:', host: 'localhost' } });
    vi.stubGlobal('WebSocket', FakeSocket);
  });
  afterEach(() => {
    for (const client of clients) client.destroy();
    clients.length = 0;
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });
  function connect() {
    const client = new SyncPartyClient('p', 'follower');
    clients.push(client);
    const socket = FakeSocket.sockets.at(-1)!;
    socket.onopen?.();
    const update = vi.fn();
    client.onPlaybackUpdate = update;
    return { client, socket, update };
  }
  function snapshot(socket: FakeSocket, overrides: Partial<PartyStatePayload> = {}) {
    socket.receive({ type: 'syncState', party: { ...party, ...overrides }, members: [],
      messages: [], queue: [], poll: null, serverEpochMs: 100_000, seq: 1 });
  }

  it('applies the snapshot on join and reconnect without requiring control', () => {
    const { client, socket, update } = connect();
    snapshot(socket, { state: 'playing', position: 10, positionUpdatedServerMs: 90_000 });
    expect(client.canControl).toBe(false);
    expect(update).toHaveBeenLastCalledWith('playing', 20, '');
    socket.onclose?.();
    vi.advanceTimersByTime(1000);
    const reconnected = FakeSocket.sockets.at(-1)!;
    reconnected.onopen?.();
    snapshot(reconnected, { position: 42 });
    expect(update).toHaveBeenLastCalledWith('paused', 42, '');
  });

  it('starts at the server countdown deadline and cancels a superseded start', () => {
    const { socket, update } = connect();
    snapshot(socket);
    socket.receive({ type: 'countdown', seconds: 3, targetServerEpochMs: 103_000,
      position: 25, causedByUserId: 'host', causedByName: 'Host', seq: 2 });
    expect(update).toHaveBeenLastCalledWith('paused', 25, 'Host');
    vi.advanceTimersByTime(2999);
    expect(update).toHaveBeenLastCalledWith('paused', 25, 'Host');
    vi.advanceTimersByTime(1);
    expect(update).toHaveBeenLastCalledWith('playing', 25, 'Host');
    socket.receive({ type: 'countdown', seconds: 3, targetServerEpochMs: 106_000,
      position: 30, causedByUserId: 'host', causedByName: 'Host', seq: 3 });
    socket.receive({ type: 'playbackUpdate', action: 'pause', state: 'paused', position: 31,
      serverEpochMs: 103_000, causedByUserId: 'host', causedByName: 'Host', seq: 4 });
    vi.advanceTimersByTime(4000);
    expect(update).toHaveBeenLastCalledWith('paused', 31, 'Host');
  });

  it('uses clock offset and sends browser camelCase commands', () => {
    const { client, socket } = connect();
    vi.advanceTimersByTime(100);
    socket.receive({ type: 'pong', clientEpochMs: 100_000, serverEpochMs: 105_050 });
    expect(client.clockOffsetMs).toBe(5000);
    expect(client.rttMs).toBe(100);
    client.grantControl('u');
    expect(socket.send).toHaveBeenLastCalledWith('{"type":"grantControl","userId":"u"}');
  });

  it('starts from the snapshot clock, then trusts the fastest round trip', () => {
    const { client, socket, update } = connect();
    // This computer is five seconds late: without correction it would start five seconds behind.
    socket.receive({ type: 'syncState', party: { ...party, state: 'playing', position: 10, positionUpdatedServerMs: 95_000 },
      members: [], messages: [], queue: [], poll: null, serverEpochMs: 105_000, seq: 1 });
    expect(update).toHaveBeenLastCalledWith('playing', 20, '');
    vi.advanceTimersByTime(20);
    socket.receive({ type: 'pong', clientEpochMs: 100_000, serverEpochMs: 105_010 });
    vi.advanceTimersByTime(2000);
    socket.receive({ type: 'pong', clientEpochMs: 100_020, serverEpochMs: 106_900 });
    expect(client.clockOffsetMs).toBe(5000);
  });

  it('stops asking once the session is over, but retries after an outage', async () => {
    const ended = vi.fn();
    const fetch = vi.fn().mockRejectedValueOnce(new TypeError('offline')).mockResolvedValue(new Response('{}', { status: 404 }));
    vi.stubGlobal('fetch', fetch);
    const { client, socket } = connect();
    client.onPartyEnded = ended;
    snapshot(socket);
    socket.onclose?.();
    await vi.advanceTimersByTimeAsync(1000);
    expect(FakeSocket.sockets).toHaveLength(2);
    // Refused before opening, and the server does not answer: an outage.
    FakeSocket.sockets[1].onclose?.();
    await vi.advanceTimersByTimeAsync(2000);
    expect(FakeSocket.sockets).toHaveLength(3);
    FakeSocket.sockets[2].onclose?.();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(FakeSocket.sockets).toHaveLength(3);
    expect(ended).toHaveBeenCalledOnce();
  });

  it('reconnects when the server stops answering without closing', () => {
    const { socket } = connect();
    snapshot(socket);
    vi.advanceTimersByTime(10_000);
    expect(socket.close).toHaveBeenCalled();
    vi.advanceTimersByTime(1000);
    expect(FakeSocket.sockets).toHaveLength(2);
  });

  it('says what happened, once, and not to the person who did it', () => {
    const { client, socket } = connect();
    snapshot(socket);
    const act = (action: 'seek' | 'pause' | 'buffering', causedByUserId: string, seq: number) => {
      client.lastNotification = null;
      socket.receive({ type: 'playbackUpdate', action, state: 'paused', position: 65, serverEpochMs: 100_000, causedByUserId, causedByName: 'Ana', seq });
      return client.lastNotification as { text: string } | null;
    };
    expect(act('seek', 'host', 2)?.text).toBe('Ana : saut à 01:05');
    expect(act('pause', 'host', 3)?.text).toBe('Ana a mis en pause');
    expect(act('pause', 'follower', 4)).toBeNull();
    expect(act('buffering', 'host', 5)?.text).toContain('Ana');

    const member = { userId: 'ben', displayName: 'Ben', role: 'participant' as const, isReady: false, isBuffering: false, isOnline: false, joinedAt: 1, hasControl: false };
    client.lastNotification = null;
    socket.receive({ type: 'memberJoined', member });
    expect(client.lastNotification).toBeNull();
    socket.receive({ type: 'memberJoined', member: { ...member, isOnline: true } });
    expect(client.lastNotification).not.toBeNull();
    socket.receive({ type: 'memberLeft', userId: 'ben', displayName: 'Ben', gone: false });
    expect(client.members).toHaveLength(1);
    socket.receive({ type: 'memberLeft', userId: 'ben', displayName: 'Ben', gone: true });
    expect(client.members).toHaveLength(0);
  });
});
