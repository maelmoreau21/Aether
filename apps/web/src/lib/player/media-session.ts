/**
 * The system's media controls (keyboard and headset keys, lock screen, mini window) are unique per
 * page, and two players want them. The music owns them by default; the video takes them while it is
 * open and gives them back when it closes.
 */
export type SessionHandlers = Partial<Record<MediaSessionAction, MediaSessionActionHandler | null>>;
export type VideoState = { position: number; duration: number; paused: boolean; speed: number };

const ACTIONS: readonly MediaSessionAction[] = ['play', 'pause', 'stop', 'seekbackward', 'seekforward', 'seekto', 'previoustrack', 'nexttrack'];

let music: (() => void) | undefined;
let video: symbol | undefined;

function system(): MediaSession | undefined {
  return typeof navigator !== 'undefined' && 'mediaSession' in navigator ? navigator.mediaSession : undefined;
}

export function setHandlers(handlers: SessionHandlers): void {
  const session = system();
  if (!session) return;
  for (const action of ACTIONS) {
    // Browsers refuse the actions they do not know.
    try { session.setActionHandler(action, handlers[action] ?? null); } catch { /* Optional control. */ }
  }
}

function clear(): void {
  const session = system();
  if (!session) return;
  session.metadata = null;
  session.playbackState = 'none';
  try { session.setPositionState?.(); } catch { /* Optional display. */ }
  setHandlers({});
}

/** Installs the music controls now, or as soon as the video gives them back. */
export function ownMusicSession(install: () => void): () => void {
  music = install;
  if (!video) install();
  return () => {
    if (music !== install) return;
    music = undefined;
    if (!video) clear();
  };
}

/** Runs a change to the music's metadata unless a video has the controls. */
export function whenMusicOwns(change: () => void): void {
  if (!video) change();
}

export class VideoSession {
  private readonly token = Symbol('video');
  private shown: (VideoState & { at: number }) | undefined;

  constructor() { video = this.token; }

  describe(title: string, artwork: string, handlers: SessionHandlers): void {
    const session = system();
    if (!session || video !== this.token) return;
    this.shown = undefined;
    if (typeof MediaMetadata !== 'undefined') session.metadata = new MediaMetadata({ title, artwork: artwork ? [{ src: artwork }] : [] });
    setHandlers(handlers);
  }

  /** Called several times a second: the system extrapolates, so only real changes are sent. */
  update(state: VideoState, now = Date.now()): void {
    const session = system();
    if (!session || video !== this.token) return;
    const last = this.shown;
    const expected = last ? last.position + (last.paused ? 0 : ((now - last.at) / 1000) * last.speed) : NaN;
    if (last && last.paused === state.paused && last.speed === state.speed && last.duration === state.duration && Math.abs(expected - state.position) < 1.5) return;
    this.shown = { ...state, at: now };
    session.playbackState = state.paused ? 'paused' : 'playing';
    if (!(state.duration > 0) || !(state.speed > 0)) return;
    try {
      session.setPositionState?.({ duration: state.duration, playbackRate: state.speed, position: Math.min(state.duration, Math.max(0, state.position)) });
    } catch { /* Optional display. */ }
  }

  release(): void {
    if (video !== this.token) return;
    video = undefined;
    clear();
    music?.();
  }
}
