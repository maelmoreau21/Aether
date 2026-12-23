import { describe, expect, it } from 'vitest';
import {
  isForeignAudio, languageDefaults, playbackPreferences, trackPreferences, SKIP_SECONDS,
  segmentBehavior, segmentBehaviorPatch, skippableKinds, segmentBehaviors
} from './playback-preferences';

describe('per-segment player behaviour', () => {
  it('offers every segment, without skipping it, until the account chose', () => {
    for (const kind of skippableKinds) expect(segmentBehavior({}, kind)).toBe('ask');
  });
  it('reads the existing booleans of accounts created before the three-way choice', () => {
    expect(segmentBehavior({ autoSkipIntro: true }, 'intro')).toBe('auto_skip');
    expect(segmentBehavior({ skipCreditsEnabled: false, autoSkipCredits: true }, 'credits')).toBe('off');
    expect(segmentBehavior({ skipRecapEnabled: true, autoSkipRecap: false }, 'recap')).toBe('ask');
  });
  it('writes a choice that reads back as itself, kind by kind', () => {
    for (const kind of skippableKinds) {
      for (const behavior of segmentBehaviors) {
        expect(segmentBehavior(segmentBehaviorPatch(kind, behavior), kind)).toBe(behavior);
      }
    }
    expect(segmentBehaviorPatch('intro', 'off')).toEqual({ skipIntroEnabled: false, autoSkipIntro: false });
    expect(segmentBehaviorPatch('credits', 'auto_skip')).toEqual({ skipCreditsEnabled: true, autoSkipCredits: true });
  });
});

describe('playback account defaults', () => {
  it('enables automatic episode chaining and ten-second skips by default', () => {
    expect(playbackPreferences({})).toEqual({ autoplayNextEpisode: true, askStillWatching: true, skipBackSeconds: 10, skipForwardSeconds: 10 });
    expect(playbackPreferences({ askStillWatching: false }).askStillWatching).toBe(false);
    expect(playbackPreferences({ autoplayNextEpisode: false })).toEqual({ autoplayNextEpisode: false, askStillWatching: true, skipBackSeconds: 10, skipForwardSeconds: 10 });
  });
  it('applies independent backward and forward durations', () => {
    for (const skipBackSeconds of SKIP_SECONDS) {
      expect(playbackPreferences({ autoplayNextEpisode: true, skipBackSeconds, skipForwardSeconds: 60 }))
        .toEqual({ autoplayNextEpisode: true, askStillWatching: true, skipBackSeconds, skipForwardSeconds: 60 });
    }
  });
  it('ignores malformed values from an obsolete or unavailable server', () => {
    for (const invalid of [0, -10, 600, 1.5, NaN, Infinity, '30', null]) {
      expect(playbackPreferences({ autoplayNextEpisode: 'true', skipBackSeconds: invalid, skipForwardSeconds: invalid }))
        .toEqual({ autoplayNextEpisode: false, askStillWatching: true, skipBackSeconds: 10, skipForwardSeconds: 10 });
    }
  });
});

describe('track selection policy', () => {
  const audioTrack = { mediaId: 'movie', trackId: 'internal-2', language: 'eng' };
  const subtitlePreference = { enabled: true, language: 'en', forced: false, sdh: true };
  it('keeps remembering choices by default, independently of configured languages', () => {
    expect(trackPreferences({ audioLanguage: 'fr', subtitles: 'forced', audioTrack, subtitlePreference }))
      .toMatchObject({ rememberAudioSelections: true, rememberSubtitleSelections: true, playDefaultAudioTrack: false,
        audioTrack, audioLanguage: 'en', subtitlePreference });
  });
  it('ignores saved choices when memory is disabled and uses configured defaults', () => {
    expect(trackPreferences({ audioLanguage: 'fr', subtitles: 'always', audioTrack, subtitlePreference,
      rememberAudioSelections: false, rememberSubtitleSelections: false, playDefaultAudioTrack: true }))
      .toMatchObject({ audioTrack: undefined, audioLanguage: 'fr', subtitlePreference: { enabled: true, language: 'fr', forced: false }, playDefaultAudioTrack: true });
  });
  it('remembers an explicit subtitle off choice and preserves old audioTrack payloads', () => {
    expect(trackPreferences({ subtitles: 'always', subtitlePreference: { enabled: false } }).subtitlePreference).toEqual({ enabled: false });
    expect(trackPreferences({ audioLanguage: 'fr-CA', audioTrack: { mediaId: 'movie', trackId: 'old' } }).audioLanguage).toBe('fr');
    expect(trackPreferences({ subtitles: 'off', rememberSubtitleSelections: false, subtitlePreference }).subtitlePreference).toEqual({ enabled: false });
  });
});

describe('audio and subtitle languages are independent of the interface language', () => {
  it('uses the interface language only when nothing else was chosen', () => {
    expect(languageDefaults({})).toEqual({ audio: 'fr', subtitle: 'fr' });
    expect(languageDefaults({ locale: 'en' })).toEqual({ audio: 'en', subtitle: 'en' });
  });
  it('lets audio, subtitles and metadata each have their own language', () => {
    expect(languageDefaults({ locale: 'fr', audioLanguage: 'original', metadataLocale: 'en-GB' })).toEqual({ audio: 'original', subtitle: 'en' });
    expect(languageDefaults({ locale: 'fr', audioLanguage: 'ja', subtitleLanguage: 'de', metadataLocale: 'en' })).toEqual({ audio: 'ja', subtitle: 'de' });
  });
  it('builds the default subtitle choice from the subtitle language, not from French', () => {
    const always = trackPreferences({ locale: 'en', subtitles: 'always', subtitleLanguage: 'es' });
    expect(always.subtitlePreference).toEqual({ enabled: true, language: 'es', forced: false });
    expect(trackPreferences({ locale: 'en' }).audioLanguage).toBe('en');
    expect(trackPreferences({ locale: 'fr' }).audioLanguage).toBe('fr');
  });
});

describe('subtitles in original version (VO) are remembered on their own', () => {
  it('turns full subtitles on for every VO once chosen in VO, not for films in my language', () => {
    const vo = { enabled: true, language: 'fr', forced: false };
    const policy = trackPreferences({ locale: 'fr', subtitlePreference: { enabled: false }, subtitlePreferenceForeign: vo });
    expect(policy.foreignSubtitlePreference).toEqual(vo);
    expect(policy.subtitlePreference).toEqual({ enabled: false });
  });
  it('the VO mode enables subtitles in the reading language until another VO choice is made', () => {
    expect(trackPreferences({ locale: 'fr', subtitles: 'foreign' }).foreignSubtitlePreference).toEqual({ enabled: true, language: 'fr', forced: false });
    expect(trackPreferences({ locale: 'fr', subtitles: 'foreign' }).subtitlePreference).toBeUndefined();
    expect(trackPreferences({ subtitles: 'foreign', subtitlePreference: { enabled: false } }).foreignSubtitlePreference).toEqual({ enabled: true, language: 'fr', forced: false });
  });
  it('accounts that never chose in VO keep their single previous choice', () => {
    const old = { enabled: true, language: 'fr', forced: false };
    expect(trackPreferences({ subtitlePreference: old }).foreignSubtitlePreference).toEqual(old);
    expect(trackPreferences({ subtitles: 'off', rememberSubtitleSelections: false, subtitlePreferenceForeign: old }).foreignSubtitlePreference).toEqual({ enabled: false });
  });
  it('compares the spoken language with the language subtitles are read in', () => {
    expect(isForeignAudio('eng', 'fr')).toBe(true);
    expect(isForeignAudio('fre', 'fr')).toBe(false);
    expect(isForeignAudio('fr-CA', 'fr')).toBe(false);
    expect(isForeignAudio('und', 'fr')).toBe(false);
    expect(isForeignAudio(undefined, 'fr')).toBe(false);
  });
});
