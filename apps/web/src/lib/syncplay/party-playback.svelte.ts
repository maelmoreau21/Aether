import type { Player } from '../player/types';
import type { SyncPartyClient } from './sync-client.svelte';
import { evaluateDriftCorrection } from './sync-math';

/** What the player shell knows about the media element. */
export interface PartyScreen {
  player(): Player | undefined;
  /** A source is loading or a track is changing: commands wait until it is over. */
  busy(): boolean;
  /** The picture is stuck for lack of data. */
  stalled(): boolean;
  /** Seconds already downloaded after the current position. */
  ahead(): number;
  /** The viewer's own player moved because of the group (statistics). */
  onJump?(to: number, from: number): void;
  onProblem(message: string): void;
}

/** A shorter hiccup (every seek causes one) is not worth stopping everyone. */
export const STALL_MS = 700;
/** Reserve to rebuild before telling the group to go on, else it stops again at once. */
export const RESERVE_S = 4;
/** Beyond this gap, catching up by speed alone would take too long: jump. */
const JUMP_S = 3;
const FIRST_PAUSE_BETWEEN_JUMPS_MS = 4000;
const LONGEST_PAUSE_BETWEEN_JUMPS_MS = 30_000;

/**
 * Keeps this screen on the group's position. The server owns the truth (`client.party`); this class
 * only ever moves the local player, never the group, except to say "I am loading" and "I am back".
 */
export class PartyPlayback {
  /**
   * Why this screen does not follow a group that is playing: the browser refuses to start without a
   * click, or something outside the group stopped it (call, headphones, sleep timer). It then waits
   * for the viewer instead of fighting them.
   */
  detached = $state<'blocked' | 'paused' | null>(null);

  private run = 0;
  private starting = false;
  private pending = false;
  /** The last state applied here was "playing". */
  private following = false;
  private correcting = false;
  private pausedSince: number | undefined;
  private landing: { at: number; to: number } | undefined;
  /** Usual time between asking for a position and seeing it play: aimed ahead by that much. */
  private lead = 0;
  private nextJumpAt = 0;
  private jumpPause = FIRST_PAUSE_BETWEEN_JUMPS_MS;
  private stallTimer: ReturnType<typeof setTimeout> | undefined;
  private reported = false;
  private loaded = false;
  private readonly clock: ReturnType<typeof setInterval>;

  constructor(private client: SyncPartyClient, private screen: PartyScreen) {
    // The media element is silent while paused: a clock notices what no event announces.
    this.clock = setInterval(() => this.tick(), 500);
  }

  /** Where the group is. `playing` is false during a countdown and once the title is over. */
  goal(): { playing: boolean; position: number; over: boolean } | null {
    const party = this.client.party;
    if (!party) return null;
    const started = party.state === 'playing' && party.positionUpdatedServerMs <= this.client.getCurrentServerEpochMs();
    const position = this.client.getComputedPartyPosition();
    const duration = this.screen.player()?.state().duration ?? 0;
    const over = Number.isFinite(duration) && duration > 0 && position >= duration - 0.05;
    return { playing: started && !over, position: over ? duration : position, over };
  }

  /** Applies the group's state, now or as soon as the player can. */
  async apply(): Promise<void> {
    const player = this.screen.player();
    const goal = this.goal();
    if (!player || !goal || this.screen.busy()) { this.pending = true; return; }
    this.pending = false;
    const run = ++this.run;
    this.starting = false;
    const { paused, position } = player.state();
    this.following = goal.playing;
    if (!goal.playing) {
      this.detached = null;
      this.steady(player);
      // Also cancels a start still waiting for data.
      player.pause();
      if (Math.abs(position - goal.position) > 0.25) this.move(player, goal.position);
      this.landing = undefined;
      return;
    }
    // Already playing: small gaps are absorbed by `tick`, without a cut.
    if (!paused) return;
    if (Math.abs(position - goal.position) > 0.3) this.move(player, goal.position);
    this.starting = true;
    try {
      await player.play();
      if (run === this.run) this.detached = null;
    } catch (cause) {
      // Replaced by a newer command, which cancelled this start: nothing went wrong.
      if (run !== this.run) return;
      if (cause instanceof DOMException && cause.name === 'NotAllowedError') this.detached = 'blocked';
      else {
        this.detached = 'paused';
        this.screen.onProblem(cause instanceof Error ? cause.message : String(cause));
      }
    } finally {
      if (run === this.run) { this.starting = false; this.pausedSince = undefined; }
    }
  }

  /** The viewer asks to join the group again. */
  rejoin(): void {
    this.detached = null;
    this.pausedSince = undefined;
    void this.apply();
  }

  /** The current title is loaded (`true`) or another one is being loaded. */
  setLoaded(loaded: boolean): void {
    this.loaded = loaded;
    clearTimeout(this.stallTimer); this.stallTimer = undefined;
    this.landing = undefined; this.nextJumpAt = 0; this.jumpPause = FIRST_PAUSE_BETWEEN_JUMPS_MS;
    if (!loaded) { this.run++; this.starting = false; this.following = false; this.detached = null; }
    this.recovered();
    this.client.setReady(loaded);
  }

  /** After a reconnection the server has forgotten what this screen had told it. */
  reconnected(): void {
    this.reported = false;
    if (this.loaded) this.client.setReady(true);
  }

  /** The media element lacks data. */
  stalled(): void {
    if (this.stallTimer || this.reported || !this.goal()?.playing) return;
    this.stallTimer = setTimeout(() => {
      this.stallTimer = undefined;
      const player = this.screen.player();
      if (!player || this.screen.busy() || !this.screen.stalled() || !this.goal()?.playing) return;
      this.reported = true;
      this.client.setBuffering(true, player.state().position);
    }, STALL_MS);
  }

  /** The media element can play again. */
  ready(): void {
    clearTimeout(this.stallTimer); this.stallTimer = undefined;
    this.checkReserve();
  }

  /** Follows the group: called on every time update and twice a second. */
  tick(now = Date.now()): void {
    if (this.screen.busy()) return;
    if (this.pending) { void this.apply(); return; }
    this.checkReserve();
    const player = this.screen.player();
    const goal = this.goal();
    if (!player || !goal?.playing || this.starting || !this.client.connected) return;
    // A countdown just ended: no message announces it, and a timer may fire a moment too early.
    if (!this.following) { void this.apply(); return; }
    const state = player.state();
    if (state.paused) {
      this.pausedSince ??= now;
      if (now - this.pausedSince >= 1000) this.detached ??= 'paused';
      return;
    }
    this.pausedSince = undefined;
    this.detached = null;
    if (this.landing) {
      const played = state.position - this.landing.to;
      // Not there yet. A lost seek is given up after a while.
      if (played < 0.05 && now - this.landing.at < 15_000) return;
      const delay = Math.min(8, Math.max(0, (now - this.landing.at) / 1000 - Math.max(0, played)));
      this.lead = this.lead ? (this.lead + delay) / 2 : delay;
      this.landing = undefined;
    }
    const gap = Math.abs(state.position - goal.position);
    // Every speed change is slightly audible: start at a quarter of a second, stop when aligned.
    const correction = evaluateDriftCorrection(state.position, goal.position, {
      toleranceSeconds: this.correcting ? 0.06 : 0.25,
      rateThresholdSeconds: JUMP_S,
      rateAdjustmentSpeed: gap > 1 ? 0.1 : 0.05
    });
    if (correction.action === 'none') {
      this.steady(player);
      this.jumpPause = FIRST_PAUSE_BETWEEN_JUMPS_MS;
      return;
    }
    // A slow source cannot be fixed by jumping again and again: each jump makes it load anew.
    if (correction.action === 'seek' && now >= this.nextJumpAt) {
      this.nextJumpAt = now + this.jumpPause;
      this.jumpPause = Math.min(LONGEST_PAUSE_BETWEEN_JUMPS_MS, this.jumpPause * 2);
      this.steady(player);
      this.move(player, goal.position + this.lead);
      return;
    }
    this.correcting = true;
    const rate = correction.action === 'seek' ? (correction.drift < 0 ? 1.1 : 0.9) : correction.playbackRate;
    if (Math.abs(state.speed - rate) > 0.001) player.setSpeed(rate);
  }

  destroy(): void {
    clearInterval(this.clock);
    clearTimeout(this.stallTimer);
    this.run++;
    this.detached = null;
    const player = this.screen.player();
    if (player) this.steady(player);
  }

  private steady(player: Player): void {
    this.correcting = false;
    if (Math.abs(player.state().speed - 1) > 0.001) player.setSpeed(1);
  }

  private move(player: Player, to: number): void {
    const { position, duration } = player.state();
    const target = Math.max(0, duration > 0 ? Math.min(to, duration) : to);
    this.landing = { at: Date.now(), to: target };
    player.seek(target);
    if (Math.abs(target - position) > 1) this.screen.onJump?.(target, position);
  }

  private checkReserve(): void {
    if (!this.reported) return;
    const state = this.screen.player()?.state();
    const left = state && state.duration > 0 ? state.duration - state.position : Infinity;
    if (!this.screen.stalled() && this.screen.ahead() >= Math.min(RESERVE_S, Math.max(0, left - 0.2))) this.recovered();
  }

  private recovered(): void {
    if (!this.reported) return;
    this.reported = false;
    this.client.setBuffering(false, this.screen.player()?.state().position ?? 0);
  }
}
