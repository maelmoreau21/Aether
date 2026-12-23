import { get, writable } from 'svelte/store';
import { session, getSessionGeneration, onSessionGenerationChange } from './auth/session';
import type { SubtitlePreference } from './player/subtitle-preference';
import { sanitizeSubtitleStyle, type SubtitleStyle } from './player/subtitle-style';
import type { ArtworkRotationPolicy } from './catalog/artwork-rotation-policy.svelte';
import { registerLocalePersistence, tr, type SupportedLocale } from './i18n';

export type HomeSection = 'hero' | 'continue' | 'tonight' | 'films' | 'series' | 'rated';
export const DEFAULT_HOME_SECTIONS: HomeSection[] = ['hero', 'continue', 'tonight', 'films', 'series', 'rated'];
export type Preferences = {
  theme?: 'light' | 'dark' | 'system'; locale?: SupportedLocale; audioLanguage?: string;
  /** Titles, summaries and taglines. Absent: follow the interface language. */
  metadataLocale?: string; metadataFallbackLocales?: string[];
  /** Posters and other artwork. Absent: follow the metadata language. */
  artworkLocale?: string;
  /** Subtitles selected by default. Absent: the metadata language. */
  subtitleLanguage?: string;
  /** `foreign`: full subtitles when the audio is not in the subtitle language (original version). */
  subtitles?: 'forced' | 'foreign' | 'always' | 'off'; audioTrack?: { mediaId: string; trackId: string; language?: string };
  rememberAudioSelections?: boolean; rememberSubtitleSelections?: boolean; playDefaultAudioTrack?: boolean;
  hidePlayedInLatest?: boolean;
  /** Playlists built from the favourites (films, series). On unless set to `false`. */
  autoPlaylists?: boolean;
  homeSections?: HomeSection[]; cardSize?: 'small' | 'medium' | 'large';
  cardDensity?: 'comfortable' | 'compact'; accentColor?: 'orange' | 'blue' | 'violet' | 'green';
  offsets?: { audio: number; subtitle: number }; subtitlePreference?: SubtitlePreference;
  /** Last subtitle choice made while the audio was in another language (VO): reused for every VO. */
  subtitlePreferenceForeign?: SubtitlePreference;
  subtitleStyle?: SubtitleStyle;
  skipIntroEnabled?: boolean; skipCreditsEnabled?: boolean;
  autoSkipIntro?: boolean; autoSkipCredits?: boolean;
  skipRecapEnabled?: boolean; autoSkipRecap?: boolean;
  /** `false`: no preview thumbnails when hovering the timeline. Absent: shown. */
  trickplayPreviews?: boolean;
  /** `false`: never ask whether someone is still watching. Absent: asked. */
  askStillWatching?: boolean;
  autoplayNextEpisode?: boolean; skipBackSeconds?: number; skipForwardSeconds?: number;
  artworkRotation?: ArtworkRotationPolicy;
  /** Fallback transcoding: `auto`, `original` or a maximum height. */
  streamingQuality?: 'auto' | 'original' | '2160' | '1440' | '1080' | '720' | '480' | '360';
  /** kbit/s ceiling for remote viewing; 0 or absent means unlimited. */
  maxBitrateKbps?: number;
  hdrToneMapping?: 'auto' | 'always' | 'never';
  audioChannels?: 'stereo' | 'surround' | 'passthrough';
  audioEnhancement?: 'off' | 'normalize' | 'night';
  preferAudioDescription?: boolean;
  preferSdhSubtitles?: boolean;
  adminExtensionPins?: string[];
  adminExtensionPinNames?: Record<string, string>;
};
/** A `null` value removes the preference on the server and here (back to its default). */
export type PreferencePatch = { [K in keyof Preferences]?: Preferences[K] | null };
function applyPatch(base: Preferences, patch: PreferencePatch): Preferences {
  const next: Record<string, unknown> = { ...base };
  for (const [key, value] of Object.entries(patch)) {
    if (value === null) delete next[key]; else if (value !== undefined) next[key] = value;
  }
  return next as Preferences;
}
export const preferenceState = writable<Preferences>({});
let current: Preferences = {};
let owner: string | null = null;
let queue: Promise<void> = Promise.resolve();
let revision=0;
let pendingSaves=0;
export const preferenceSyncError = writable('');

onSessionGenerationChange(() => {
  current = {}; preferenceState.set({}); owner = null; preferenceSyncError.set('');
  // Global browser keys are compatibility mirrors, never a source for a new account.
  if (typeof localStorage !== 'undefined') {
    try { for (const key of ['media_theme', 'media_locale', 'media_pref_audio', 'media_pref_subtitles']) localStorage.removeItem(key); } catch { /* Optional browser cache. */ }
  }
});

function mirror(value: Preferences, userId: string) {
  if (typeof localStorage === 'undefined') return;
  try {
    const values: Record<string, string | undefined> = {
      media_theme: value.theme, media_locale: value.locale, media_pref_audio: value.audioLanguage,
      media_pref_subtitles: value.subtitles,
      [`media_audio_${userId}`]: value.audioLanguage,
      [`media_audio_track_${userId}`]: value.audioTrack ? JSON.stringify(value.audioTrack) : undefined,
      [`media_offsets_${userId}`]: value.offsets ? JSON.stringify(value.offsets) : undefined,
      [`media_subtitle_${userId}`]: value.subtitlePreference ? JSON.stringify(value.subtitlePreference) : undefined,
      [`media_subtitle_style_${userId}`]: value.subtitleStyle ? JSON.stringify(value.subtitleStyle) : undefined
    };
    for (const [key, content] of Object.entries(values)) {
      if (content === undefined) localStorage.removeItem(key); else localStorage.setItem(key, content);
    }
  } catch { /* Server preferences work even when browser cache is unavailable. */ }
}

export function preferences(): Preferences { return current; }

function legacyPreferences(userId: string, loaded: Preferences): Preferences {
  if (typeof localStorage === 'undefined') return {};
  const patch: Preferences = {};
  const read = (key: string): string | null => {
    try { const value = localStorage.getItem(key); return value !== null && value.length <= 1024 ? value : null; } catch { return null; }
  };
  const object = (key: string): Record<string, unknown> | null => {
    try { const value: unknown = JSON.parse(read(key) ?? 'null'); return value !== null && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : null; } catch { return null; }
  };
  const language = (value: unknown): value is string => typeof value === 'string' && /^[a-zA-Z0-9-]{2,35}$/.test(value);
  if (loaded.audioLanguage === undefined) {
    const audio = read(`media_audio_${userId}`);
    if (language(audio)) patch.audioLanguage = audio;
  }
  if (loaded.audioTrack === undefined) {
    const track = object(`media_audio_track_${userId}`);
    const identifier = (value: unknown): value is string => typeof value === 'string' && value.length > 0 && new TextEncoder().encode(value).length <= 256 && !Array.from(value).some(character => character.charCodeAt(0) < 32 || character.charCodeAt(0) === 127);
    if (track && identifier(track.mediaId) && identifier(track.trackId)) patch.audioTrack = { mediaId: track.mediaId, trackId: track.trackId };
  }
  if (loaded.offsets === undefined) {
    const offsets = object(`media_offsets_${userId}`);
    if (offsets && typeof offsets.audio === 'number' && typeof offsets.subtitle === 'number' && Number.isFinite(offsets.audio) && Number.isFinite(offsets.subtitle) && Math.abs(offsets.audio) <= 30 && Math.abs(offsets.subtitle) <= 30) patch.offsets = { audio: offsets.audio, subtitle: offsets.subtitle };
  }
  if (loaded.subtitlePreference === undefined) {
    const subtitle = object(`media_subtitle_${userId}`);
    if (subtitle && typeof subtitle.enabled === 'boolean' && (subtitle.language === undefined || language(subtitle.language)) && (subtitle.forced === undefined || typeof subtitle.forced === 'boolean') && (subtitle.sdh === undefined || typeof subtitle.sdh === 'boolean')) {
      patch.subtitlePreference = { enabled: subtitle.enabled };
      if (language(subtitle.language)) patch.subtitlePreference.language = subtitle.language;
      if (typeof subtitle.forced === 'boolean') patch.subtitlePreference.forced = subtitle.forced;
      if (typeof subtitle.sdh === 'boolean') patch.subtitlePreference.sdh = subtitle.sdh;
    }
  }
  if (loaded.subtitleStyle === undefined) {
    const styleObj = object(`media_subtitle_style_${userId}`);
    if (styleObj) {
      const sanitized = sanitizeSubtitleStyle(styleObj);
      if (Object.keys(sanitized).length > 0) patch.subtitleStyle = sanitized;
    }
  }
  if (loaded.adminExtensionPins === undefined) {
    try {
      const rawPins = JSON.parse(localStorage.getItem(`media_admin_extension_pins_${userId}`) ?? 'null') as unknown;
      const validId = (id: unknown): id is string => typeof id === 'string' && /^[a-z0-9][a-z0-9._-]{0,63}$/.test(id);
      if (Array.isArray(rawPins)) {
        const pins = [...new Set(rawPins.filter(validId))].slice(0, 32);
        if (pins.length > 0) {
          patch.adminExtensionPins = pins;
          const rawNames = object(`media_admin_extension_pin_names_${userId}`);
          if (rawNames) {
            const pinNames = Object.fromEntries(
              Object.entries(rawNames)
                .filter(([id, name]) => validId(id) && typeof name === 'string' && name.length > 0)
                .slice(0, 32)
                .map(([id, name]) => [id, (name as string).slice(0, 80)])
            );
            if (Object.keys(pinNames).length > 0) patch.adminExtensionPinNames = pinNames;
          }
        }
      }
    } catch { /* Optional browser cache. */ }
  }
  return patch;
}

let hydration: { generation: number; promise: Promise<Preferences | null> } | undefined;

/** Share startup/focus refreshes, without carrying preferences across accounts. */
export function hydratePreferences(): Promise<Preferences | null> {
  const generation = getSessionGeneration();
  if (hydration?.generation === generation) return hydration.promise;
  const promise = fetchPreferences().finally(() => {
    if (hydration?.promise === promise) hydration = undefined;
  });
  hydration = { generation, promise };
  return promise;
}

export function ensurePreferences(): Promise<Preferences | null> {
  if (hydration?.generation === getSessionGeneration()) return hydration.promise;
  return owner === get(session)?.user.id ? Promise.resolve(current) : hydratePreferences();
}

async function fetchPreferences(): Promise<Preferences | null> {
  const started=revision;
  const authenticated = get(session);
  const generation = getSessionGeneration();
  if (!authenticated) return null;
  if(pendingSaves>0)await queue;
  if(generation!==getSessionGeneration())return null;
  const response = await fetch('/api/v1/preferences', { credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(10000) });
  if (generation !== getSessionGeneration()) return null;
  if (!response.ok) throw new Error(tr('unable_to_load_your_preferences'));
  const loaded: Preferences = await response.json();
  if (generation !== getSessionGeneration()) return null;
  if(started!==revision)return current;
  const migrated = legacyPreferences(authenticated.user.id, loaded);
  if (generation !== getSessionGeneration()) return null;
  if (Object.keys(migrated).length > 0) {
    const saved = await fetch('/api/v1/preferences', {
      method: 'PUT', credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(10000),
      headers: { 'content-type': 'application/json', 'x-csrf-token': authenticated.csrfToken }, body: JSON.stringify(migrated)
    });
    if (generation !== getSessionGeneration()) return null;
    if (!saved.ok) throw new Error(tr('migrating_your_local_preferences_failed'));
  }
  current = { ...loaded, ...migrated }; owner = authenticated.user.id;
  mirror(current, owner);
  preferenceState.set(current);
  return current;
}

export function savePreferences(patch: PreferencePatch): Promise<boolean> {
  const authenticated = get(session);
  const generation = getSessionGeneration();
  if (!authenticated || owner !== authenticated.user.id) return Promise.resolve(false);
  revision++;
  current = applyPatch(current, patch); mirror(current, owner); preferenceState.set(current);
  const save = async () => {
    if (generation !== getSessionGeneration()) return false;
    try {
      const response = await fetch('/api/v1/preferences', {
        method: 'PUT', credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(10000),
        headers: { 'content-type': 'application/json', 'x-csrf-token': authenticated.csrfToken }, body: JSON.stringify(patch)
      });
      if (!response.ok) throw new Error(tr('your_preferences_are_not_yet_saved'));
      if (generation === getSessionGeneration()) preferenceSyncError.set('');
      return generation === getSessionGeneration();
    } catch (error) {
      // A timeout or network failure is a DOMException/TypeError whose text ("signal timed out") is
      // not for the viewer.
      const readable = error instanceof Error && !(error instanceof DOMException) && !(error instanceof TypeError);
      if (generation === getSessionGeneration()) preferenceSyncError.set(readable ? error.message : tr('unable_to_save_the_preferences'));
      return false;
    }
  };
  pendingSaves++;
  const saved = queue.then(save, save);
  queue = saved.then(() => {}).finally(()=>pendingSaves--);
  return saved;
}

registerLocalePersistence(locale => savePreferences({ locale }));
