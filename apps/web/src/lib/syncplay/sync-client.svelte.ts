import type {
  ClientMessage,
  ControlMode,
  MemberPayload,
  ChatMessagePayload,
  PartyStatePayload,
  PollPayload,
  QueueItemPayload,
  ServerMessage
} from './types';
import {
  calculateClockOffset,
  calculateTargetPosition
} from './sync-math';

import { clock } from '../player/controls-format';
import { tr } from '../i18n';

/** Without an answer for this long the connection is dead, even if the browser has not noticed. */
const PONG_TIMEOUT_MS = 10_000;
const PING_INTERVAL_MS = 15_000;
/** Measurements taken at once on connection: the fastest round trip gives the best clock. */
const FIRST_PINGS = 4;
const KEPT_PINGS = 8;

export class SyncPartyClient {
  public party = $state<PartyStatePayload | null>(null);
  public members = $state<MemberPayload[]>([]);
  public messages = $state<ChatMessagePayload[]>([]);
  public queue = $state<QueueItemPayload[]>([]);
  public poll = $state<PollPayload | null>(null);
  public connected = $state(false);
  public clockOffsetMs = $state(0);
  public rttMs = $state(0);
  public countdownSeconds = $state<number | null>(null);
  public lastNotification = $state<{ text: string; id: number } | null>(null);
  public recentReactions = $state<{ id: string; emoji: string; name: string }[]>([]);
  /** Members who asked the organiser for the controls. */
  public controlRequests = $state<string[]>([]);

  private ws: WebSocket | null = null;
  private partyId: string;
  private currentUserId: string;
  private shouldReconnect = true;
  private reconnectAttempts = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private pingInterval: ReturnType<typeof setInterval> | null = null;
  private pongTimer: ReturnType<typeof setTimeout> | null = null;
  private clockSamples: { offsetMs: number; roundTripMs: number }[] = [];
  private pings = 0;
  private playbackTimer: ReturnType<typeof setTimeout> | null = null;
  private countdownInterval: ReturnType<typeof setInterval> | null = null;
  private latestSeq = 0;
  private notificationCounter = 0;
  private notificationTimer: ReturnType<typeof setTimeout> | null = null;
  static readonly NOTIFICATION_MS = 4000;

  // External hooks for player coordination
  public onPlaybackUpdate?: (state: string, position: number, causedByName: string) => void;
  /** A full picture of the session was received: on arrival and after every reconnection. */
  public onSnapshot?: () => void;
  public onError?: (message: string) => void;
  public onMediaChanged?: (mediaId: string, mediaTitle: string) => void;
  public onKicked?: () => void;
  public onPartyEnded?: (reason: string) => void;

  constructor(partyId: string, currentUserId: string) {
    this.partyId = partyId;
    this.currentUserId = currentUserId;
    this.connect();
  }

  private notify(text: string) {
    this.notificationCounter += 1;
    const id = this.notificationCounter;
    this.lastNotification = { text, id };
    // A toast is transient: without this it stayed on screen until the next event.
    if (this.notificationTimer) clearTimeout(this.notificationTimer);
    this.notificationTimer = setTimeout(() => {
      if (this.lastNotification?.id === id) this.lastNotification = null;
      this.notificationTimer = null;
    }, SyncPartyClient.NOTIFICATION_MS);
  }

  public connect() {
    if (typeof window === 'undefined') return;
    this.shouldReconnect = true;

    this.reconnectTimer = null;
    let opened = false;
    let socket: WebSocket;
    try {
      const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      socket = new WebSocket(`${protocol}//${window.location.host}/api/v1/parties/${encodeURIComponent(this.partyId)}/ws`);
    } catch (e) {
      this.onError?.(e instanceof Error ? e.message : tr('websocket_error'));
      return;
    }
    this.ws = socket;
    socket.onopen = () => {
      opened = true;
      this.connected = true;
      this.reconnectAttempts = 0;
      this.startPingLoop();
    };
    socket.onmessage = (event) => {
      let msg: ServerMessage;
      try { msg = JSON.parse(event.data) as ServerMessage; } catch { return; }
      this.handleServerMessage(msg);
    };
    socket.onclose = () => { if (this.ws === socket) this.lost(opened); };
  }

  /** The connection is gone: come back, unless the session itself is over. */
  private lost(wasOpen: boolean) {
    this.ws = null;
    this.connected = false;
    this.stopPingLoop();
    this.clearPlaybackSchedule();
    if (!this.shouldReconnect) return;
    const retry = () => {
      if (!this.shouldReconnect || this.reconnectTimer) return;
      const delay = Math.min(1000 * 2 ** this.reconnectAttempts, 10000);
      this.reconnectAttempts += 1;
      this.reconnectTimer = setTimeout(() => this.connect(), delay);
    };
    if (wasOpen) { retry(); return; }
    // Refused before opening. A socket does not say why: ask, or it would retry for ever.
    void fetch(`/api/v1/parties/${encodeURIComponent(this.partyId)}`, { credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(10000) })
      .then(async (response) => {
        const over = [401, 403, 404, 410].includes(response.status)
          || (response.ok && ((await response.json()) as { isMember?: boolean }).isMember === false);
        if (over) this.finish(tr('party_no_longer_available')); else retry();
      })
      .catch(retry);
  }

  private finish(reason: string) {
    if (!this.shouldReconnect) return;
    if (this.party) this.party.state = 'ended';
    this.destroy();
    this.onPartyEnded?.(reason);
  }

  private startPingLoop() {
    this.stopPingLoop();
    this.pings = 0;
    this.sendPing();
    this.pingInterval = setInterval(() => this.sendPing(), PING_INTERVAL_MS);
  }

  private stopPingLoop() {
    if (this.pingInterval) clearInterval(this.pingInterval);
    if (this.pongTimer) clearTimeout(this.pongTimer);
    this.pingInterval = null;
    this.pongTimer = null;
  }

  private sendPing() {
    this.pings += 1;
    this.send({ type: 'ping', clientEpochMs: Date.now() });
    if (this.pongTimer) return;
    this.pongTimer = setTimeout(() => {
      // Laptop back from sleep, network changed: the close event may take minutes.
      const dead = this.ws;
      this.lost(true);
      dead?.close();
    }, PONG_TIMEOUT_MS);
  }

  private send(msg: ClientMessage) {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  }

  private handleServerMessage(msg: ServerMessage) {
    switch (msg.type) {
      case 'pong': {
        if (this.pongTimer) { clearTimeout(this.pongTimer); this.pongTimer = null; }
        this.clockSamples = [...this.clockSamples.slice(1 - KEPT_PINGS), calculateClockOffset(msg.clientEpochMs, msg.serverEpochMs, Date.now())];
        const best = this.clockSamples.reduce((a, b) => (b.roundTripMs < a.roundTripMs ? b : a));
        this.clockOffsetMs = best.offsetMs;
        this.rttMs = best.roundTripMs;
        if (this.pings < FIRST_PINGS) this.sendPing();
        if (this.countdownSeconds !== null) this.applyPlaybackState();
        break;
      }

      case 'syncState': {
        this.party = msg.party;
        this.members = msg.members;
        this.messages = msg.messages;
        this.queue = msg.queue;
        this.poll = msg.poll;
        this.latestSeq = msg.seq;
        // Good enough until the first ping comes back: a wrong clock would start at the wrong place.
        if (!this.clockSamples.length) this.clockOffsetMs = msg.serverEpochMs - Date.now();
        this.applyPlaybackState();
        this.onSnapshot?.();
        break;
      }

      case 'playbackUpdate': {
        if (msg.seq < this.latestSeq) return; // Drop out-of-order events
        this.latestSeq = msg.seq;

        if (this.party) {
          this.party.state = msg.state;
          this.party.position = msg.position;
          this.party.positionUpdatedServerMs = msg.serverEpochMs;
        }

        this.announce(msg);
        this.applyPlaybackState(msg.causedByName);
        break;
      }

      case 'countdown': {
        if (msg.seq < this.latestSeq) return;
        this.latestSeq = msg.seq;

        if (this.party) {
          this.party.state = 'playing';
          this.party.autoStart = false;
          this.party.position = msg.position;
          this.party.positionUpdatedServerMs = msg.targetServerEpochMs;
        }
        this.applyPlaybackState(msg.causedByName);
        break;
      }

      case 'memberJoined': {
        const existingIdx = this.members.findIndex((m) => m.userId === msg.member.userId);
        const arrives = msg.member.isOnline && !this.members[existingIdx]?.isOnline && msg.member.userId !== this.currentUserId;
        if (existingIdx >= 0) {
          this.members[existingIdx] = msg.member;
        } else {
          this.members.push(msg.member);
        }
        if (arrives) this.notify(tr('joined_the_session', { displayName: msg.member.displayName }));
        break;
      }

      case 'memberLeft': {
        const member = this.members.find((m) => m.userId === msg.userId);
        if (msg.gone) this.members = this.members.filter((m) => m.userId !== msg.userId);
        else if (member) { member.isOnline = false; member.isBuffering = false; }
        this.controlRequests = this.controlRequests.filter((id) => id !== msg.userId);
        this.notify(tr('left_the_session', { displayName: msg.displayName }));
        break;
      }

      case 'memberStatus': {
        const member = this.members.find((m) => m.userId === msg.userId);
        if (member) {
          member.isReady = msg.isReady;
          member.isBuffering = msg.isBuffering;
        }
        break;
      }

      case 'hostTransferred': {
        if (this.party) {
          this.party.hostUserId = msg.newHostId;
          this.party.hostName = msg.newHostName;
        }
        for (const m of this.members) {
          m.role = m.userId === msg.newHostId ? 'host' : 'participant';
        }
        this.notify(tr('is_now_the_organiser', { newHostName: msg.newHostName }));
        break;
      }

      case 'controlGranted': {
        const m = this.members.find((mem) => mem.userId === msg.userId);
        if (m) m.hasControl = true;
        this.controlRequests = this.controlRequests.filter((id) => id !== msg.userId);
        if (msg.userId === this.currentUserId) {
          this.notify(tr('you_now_control_playback'));
        }
        break;
      }

      case 'controlRevoked': {
        const m = this.members.find((mem) => mem.userId === msg.userId);
        if (m) m.hasControl = false;
        if (msg.userId === this.currentUserId) {
          this.notify(tr('your_playback_control_was_removed'));
        }
        break;
      }

      case 'controlRequested': {
        if (this.isHost && !this.controlRequests.includes(msg.userId)) {
          this.controlRequests.push(msg.userId);
          this.notify(tr('is_asking_for_playback_control', { displayName: msg.displayName }));
        }
        break;
      }

      case 'kicked': {
        if (msg.userId === this.currentUserId) {
          this.destroy();
          this.onKicked?.();
        } else {
          this.members = this.members.filter((m) => m.userId !== msg.userId);
        }
        break;
      }

      case 'newMessage': {
        // Sent while the snapshot was being prepared, it is in both.
        if (this.messages.some((m) => m.id === msg.message.id)) break;
        this.messages.push(msg.message);
        if (this.messages.length > 100) this.messages.shift();
        break;
      }

      case 'newReaction': {
        const id = `${Date.now()}-${Math.random()}`;
        this.recentReactions.push({ id, emoji: msg.emoji, name: msg.displayName });
        setTimeout(() => {
          this.recentReactions = this.recentReactions.filter((r) => r.id !== id);
        }, 3500);
        break;
      }

      case 'queueUpdated': {
        this.queue = msg.queue;
        break;
      }

      case 'pollUpdated': {
        this.poll = msg.poll;
        break;
      }

      case 'mediaChanged': {
        if (this.party) {
          this.party.mediaId = msg.mediaId;
          this.party.mediaTitle = msg.mediaTitle;
          this.party.autoStart = msg.autoStart;
          this.party.state = 'waiting';
          this.party.position = 0;
          this.party.positionUpdatedServerMs = this.getCurrentServerEpochMs();
        }
        this.latestSeq = msg.seq;
        for (const m of this.members) {
          m.isReady = !msg.autoStart && m.role === 'host';
          m.isBuffering = false;
        }
        this.clearPlaybackSchedule();
        this.notify(tr('new_media_started_by', { causedByName: msg.causedByName, mediaTitle: msg.mediaTitle }));
        this.onMediaChanged?.(msg.mediaId, msg.mediaTitle);
        break;
      }

      case 'partyEnded': {
        this.finish(msg.reason);
        break;
      }

      case 'error': {
        this.onError?.(msg.message);
        break;
      }
    }
  }

  /** Says what others did; one's own actions are visible enough. */
  private announce(msg: Extract<ServerMessage, { type: 'playbackUpdate' }>) {
    const mine = msg.causedByUserId === this.currentUserId;
    const name = msg.causedByName;
    if (msg.action === 'buffering') this.notify(mine ? tr('party_waits_for_you') : tr('party_waits_for', { name }));
    else if (msg.action === 'resume') this.notify(tr('party_resumes'));
    else if (mine) return;
    else if (msg.action === 'seek') this.notify(tr('party_seeked', { name, time: clock(msg.position) }));
    else this.notify(tr(msg.action === 'play' ? 'party_played' : 'party_paused', { name }));
  }

  private clearPlaybackSchedule() {
    if (this.playbackTimer) clearTimeout(this.playbackTimer);
    if (this.countdownInterval) clearInterval(this.countdownInterval);
    this.playbackTimer = null;
    this.countdownInterval = null;
    this.countdownSeconds = null;
  }

  private applyPlaybackState(causedByName = '') {
    this.clearPlaybackSchedule();
    if (!this.party) return;
    const delay = this.party.state === 'playing'
      ? this.party.positionUpdatedServerMs - this.getCurrentServerEpochMs() : 0;
    if (delay > 0) {
      this.onPlaybackUpdate?.('paused', this.party.position, causedByName);
      this.countdownSeconds = Math.ceil(delay / 1000);
      this.countdownInterval = setInterval(() => {
        if (this.party) this.countdownSeconds = Math.max(0,
          Math.ceil((this.party.positionUpdatedServerMs - this.getCurrentServerEpochMs()) / 1000));
      }, 100);
      this.playbackTimer = setTimeout(() => {
        this.clearPlaybackSchedule();
        this.onPlaybackUpdate?.('playing', this.getComputedPartyPosition(), causedByName);
      }, delay);
    } else {
      this.onPlaybackUpdate?.(this.party.state, this.getComputedPartyPosition(), causedByName);
    }
  }

  // --- Public Action Methods ---

  public setReady(ready: boolean) {
    this.send({ type: 'setReady', ready });
  }

  public setBuffering(buffering: boolean, position: number) {
    this.send({ type: 'setBuffering', buffering, position });
  }

  public play(position: number, countdown?: number) {
    this.send({ type: 'play', position, countdown });
  }

  public pause(position: number) {
    this.send({ type: 'pause', position });
  }

  public seek(position: number) {
    this.send({ type: 'seek', position });
  }

  public sendChat(content: string) {
    this.send({ type: 'chatMessage', content });
  }

  public sendReaction(emoji: string) {
    this.send({ type: 'reaction', emoji });
  }

  public requestControl() {
    this.send({ type: 'requestControl' });
  }

  public grantControl(userId: string) {
    this.send({ type: 'grantControl', userId });
  }

  public revokeControl(userId: string) {
    this.send({ type: 'revokeControl', userId });
  }

  public changeMedia(mediaId: string, autoStart = false) {
    this.send({ type: 'changeMedia', mediaId, autoStart });
  }

  public addToQueue(mediaId: string) {
    this.send({ type: 'addToQueue', mediaId });
  }

  public moveQueueItem(queueId: string, newIndex: number) {
    this.send({ type: 'moveQueueItem', queueId, newIndex });
  }

  public playQueueItem(queueId: string, autoStart = false) {
    this.send({ type: 'playQueueItem', queueId, autoStart });
  }

  public removeFromQueue(queueId: string) {
    this.send({ type: 'removeFromQueue', queueId });
  }

  public createPoll(question: string, options: string[]) {
    this.send({ type: 'createPoll', question, options });
  }

  public votePoll(pollId: string, optionIndex: number) {
    this.send({ type: 'votePoll', pollId, optionIndex });
  }

  public closePoll(pollId: string) {
    this.send({ type: 'closePoll', pollId });
  }

  public kickMember(userId: string) {
    this.send({ type: 'kickMember', userId });
  }

  public transferHost(newHostId: string) {
    this.send({ type: 'transferHost', newHostId });
  }

  public updateSettings(settings: {
    name?: string;
    controlMode?: ControlMode;
    isLocked?: boolean;
    waitForBuffering?: boolean;
  }) {
    this.send({ type: 'setSettings', ...settings });
  }

  public leave() {
    this.send({ type: 'leaveParty' });
    this.shouldReconnect = false;
    this.destroy();
  }

  // --- Calculations & Helper Getters ---

  public get isHost(): boolean {
    return this.party?.hostUserId === this.currentUserId;
  }

  public get canControl(): boolean {
    if (this.isHost) return true;
    if (this.party?.controlMode === 'shared') return true;
    if (this.party?.controlMode === 'request') {
      const self = this.members.find((m) => m.userId === this.currentUserId);
      return self?.hasControl ?? false;
    }
    return false;
  }

  public getCurrentServerEpochMs(): number {
    return Date.now() + this.clockOffsetMs;
  }

  public getComputedPartyPosition(): number {
    if (!this.party) return 0;
    return calculateTargetPosition(
      this.party.state,
      this.party.position,
      this.party.positionUpdatedServerMs,
      this.getCurrentServerEpochMs()
    );
  }

  public destroy() {
    this.shouldReconnect = false;
    this.stopPingLoop();
    this.clearPlaybackSchedule();
    if (this.notificationTimer) clearTimeout(this.notificationTimer);
    this.notificationTimer = null;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.ws) {
      this.ws.onclose = null;
      this.ws.close();
      this.ws = null;
    }
    this.connected = false;
  }
}
