/** The volume belongs to the device (a phone, a living-room computer), not to the account. */
const KEY = 'aether.player.volume';

export function rememberedVolume(): number {
  try {
    const stored = Number(localStorage.getItem(KEY) || 1);
    return stored > 0 && stored <= 1 ? stored : 1;
  } catch { return 1; }
}

/** Muting is for the moment: a film must never start silent without an explanation. */
export function rememberVolume(volume: number): void {
  if (!(volume > 0 && volume <= 1)) return;
  try { localStorage.setItem(KEY, String(volume)); } catch { /* Storage unavailable. */ }
}
