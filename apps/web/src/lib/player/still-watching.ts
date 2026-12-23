/**
 * Episodes follow one another until nobody seems to be there. Both conditions are needed: three
 * cartoons of seven minutes must not stop, neither must one very long film after another.
 */
export const UNATTENDED_EPISODES = 3;
export const UNATTENDED_MS = 90 * 60 * 1000;

/** Remembers when someone last did something, and how many episodes ended since. */
export class Attendance {
  private episodes = 0;
  private last: number;

  constructor(now = Date.now()) { this.last = now; }

  /** Pointer, key, remote control or another device: someone is there. */
  present(now = Date.now()): void { this.episodes = 0; this.last = now; }

  /** An episode just ended: `true` when it is time to ask before starting the next one. */
  episodeEnded(now = Date.now()): boolean {
    this.episodes++;
    return this.episodes >= UNATTENDED_EPISODES && now - this.last >= UNATTENDED_MS;
  }
}
