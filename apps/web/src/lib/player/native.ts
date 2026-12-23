import { waitForStartupBuffer } from './startup-buffer';
import type { Media, Player, PlaybackState, Source } from './types';
import { ExternalAudio } from './external-audio';
import { SegmentedAudio } from './segmented-audio';
import { ProgressiveVideo } from './progressive-video';
import { DecodedAudio, withClientAudio } from './decoded-audio';
import { chooseSource } from './source-selection';
import { AudioSelectionRetainedError } from './errors';
import { unsupportedAudio } from './compatibility';
import { PlaybackFailure, classifyHttp, classifyMediaError, failureMessage, refineFailure, withContext, type PlaybackFailureKind } from './diagnostics';
import { StartupTimeline, observeClockAdvance, observeFirstFrame, type StartupSummary } from './startup-timeline';
import { StallMonitor, browserEnvironment, lowerCeiling, planTranscode, transcodeReason, type TranscodeOptions, type TranscodePlan } from './transcode';
import { pageAudio, type AudioEnhancement } from './audio-enhancement';

import { tr } from '../i18n';
class VideoSeekTimeoutError extends Error {}

function expectsVideoTrack(source: Source | undefined): boolean {
  if (!source?.tracks?.length) return true;
  return source.tracks.some(track => track.codec_type === 'video');
}

function missingDecodedVideoFailure(source: Source | undefined): PlaybackFailure {
  const videoTrack = source?.tracks?.find(track => track.codec_type === 'video');
  const codec = videoTrack?.codec_name?.trim().toUpperCase();
  const detail = codec
    ? tr('failure_video_codec_not_decoded', { codec })
    : tr('failure_video_no_decoded_frame');
  return new PlaybackFailure('codec', failureMessage('codec', detail));
}

/** Audio tracks the chosen source plays from inside the video element. */
function selectedAudioTracks(source: Source | undefined) {
  const audios = source?.tracks?.filter(track => track.codec_type === 'audio') ?? [];
  const index = /^internal-(\d+)$/.exec(source?.audioTrackId ?? '')?.[1];
  return index === undefined ? audios : audios.filter(track => track.index === Number(index));
}

/** Whether the element decoded any sound, or `undefined` when the browser does not say. */
export function decodedAudio(video: HTMLVideoElement): boolean | undefined {
  const element = video as HTMLVideoElement & { webkitAudioDecodedByteCount?: number; mozHasAudio?: boolean };
  if (typeof element.webkitAudioDecodedByteCount === 'number') return element.webkitAudioDecodedByteCount > 0;
  if (typeof element.mozHasAudio === 'boolean') return element.mozHasAudio;
  return undefined;
}

function missingDecodedAudioFailure(source: Source | undefined): PlaybackFailure {
  const codec = [...new Set(selectedAudioTracks(source).map(track => track.codec_name?.trim().toUpperCase()).filter(Boolean))].join(', ');
  return new PlaybackFailure('codec', tr('failure_audio_not_decoded', { codec: codec || '?' }));
}

function assertSafeMediaUrl(url: string): string {
  const trimmed = url.trim();
  if (trimmed.startsWith('/')) return trimmed;
  try {
    const parsed = new URL(trimmed, typeof location !== 'undefined' ? location.origin : 'http://localhost');
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:' || parsed.protocol === 'blob:') {
      return trimmed;
    }
  } catch {
    // Invalid URL falls through to error.
  }
  throw new Error(tr('source_interrupted_or_unavailable_reload_the'));
}

// Bounded source replacement; failures and recovery remain visible to the UI.
export class NativePlayer implements Player {
  playbackInfo(): import('../statistics/collector').PlaybackInfo {
    const source = this.source;
    const audios = source?.tracks?.filter(t => t.codec_type === 'audio') ?? [];
    const index = source?.audioTrackId.match(/^internal-(\d+)$/)?.[1];
    const track = index === undefined ? (audios.length === 1 ? audios[0] : undefined) : audios.find(t => t.index === Number(index));
    return {
      mediaId: this.media?.id,
      method: !source ? 'unknown' : this.transcoding ? 'transcode' : this.externalAudio ? 'separate_audio' : this.progressiveVideo ? 'remux' : this.video.currentSrc?.includes('/prepared/video') ? 'prepared' : source.prepare ? 'remux' : 'direct',
      audio: source ? { id: source.audioTrackId, language: source.audioTrackId === 'internal-default' && audios.length > 1 ? 'und' : source.language || 'und', codec: track?.codec_name ?? '' } : undefined
    };
  }
  private media?: Media;
  private source?: Source;
  private externalAudio?: ExternalAudio;
  private pendingAudio?: ExternalAudio;
  private progressiveVideo?: ProgressiveVideo;
  private subtitle: string | null = null;
  private subtitleRevision = 0;
  private subtitleAbort?: AbortController;
  /** libass (ASS/SSA) or PGS bitmaps drawn over the video. */
  private ass?: { timeOffset: number; destroy(): Promise<void> };
  private streamOptions: TranscodeOptions = { quality: 'auto', maxKbps: 0, toneMapping: 'auto', audioChannels: 'stereo' };
  private transcoding?: TranscodePlan;
  private transcodeHeaders?: { encoder?: string; tonemap?: string };
  private stallMonitor = new StallMonitor();
  private stuckTimer?: ReturnType<typeof setInterval>;
  private enhancement: AudioEnhancement = 'off';
  private audioOffset = 0;
  /** WebVTT line, percent from the top (the subtitle style's distance from the bottom). */
  private subtitleLine = 90;
  private subtitleOffset = 0;
  private cueTimes = new WeakMap<TextTrackCue, [number, number]>();
  private preparations = new Set<AbortController>();
  private timeline = new StartupTimeline(undefined, summary => this.onStartup(summary));
  private startupObservers: Array<() => void> = [];
  private lastUrl?: string;
  /** Stage durations of the last start: first frame and first sound are reported separately. */
  startupSummary(): StartupSummary { return this.timeline.summary(); }
  private onStartup(summary: StartupSummary) {
    console.info('[media playback]', { stage: 'startup', ...summary, method: this.playbackInfo().method });
  }
  private status:(message:string)=>void = () => {};
  setStatusListener(listener:(message:string)=>void) { this.status=listener; }
  private busy = false;
  private destroyed = false;
  private startup?: AbortController;
  private pauseRevision = 0;
  private cancel?: () => void;
  private stallTimer?: ReturnType<typeof setTimeout>;
  private clearStall = () => { clearTimeout(this.stallTimer); this.stallTimer = undefined; };
  private stalled = () => {
    if (this.video.paused || this.busy || this.stallTimer) return;
    this.stallTimer = setTimeout(() => {
      this.stallTimer = undefined;
      this.pause();
      this.progressiveVideo?.destroy();this.progressiveVideo=undefined;
      this.externalAudio?.destroy();this.externalAudio=undefined;
      this.source=undefined;
      this.onError(tr('playback_blocked_for_10_seconds_reload'));
    }, 10000);
  };
  // A newer seek supersedes the previous wait. Its timeout must measure the
  // new position, not accumulated time spent on obsolete requests.
  private seeking = () => { this.clearStall(); this.stalled(); };
  private seeked = () => { if (!this.video.seeking && this.video.readyState >= 3) this.clearStall(); };
  constructor(private video: HTMLVideoElement, private onError: (message: string, kind?: PlaybackFailureKind) => void) {
    video.addEventListener('error', this.mediaError);
    video.addEventListener('waiting', this.stalled);
    video.addEventListener('stalled', this.stalled);
    video.addEventListener('playing', this.clearStall);
    video.addEventListener('pause', this.clearStall);
    video.addEventListener('seeking', this.seeking);
    video.addEventListener('seeked', this.seeked);
    video.addEventListener('waiting', this.adaptiveWaiting);
    video.addEventListener('playing', this.adaptivePlaying);
  }
  // Automatic quality: repeated or long stalls while playing step the ceiling down.
  private adaptiveWaiting = () => {
    if (this.busy || this.destroyed || this.video.seeking || this.video.paused || this.streamOptions.quality !== 'auto' || !this.media?.transcode || this.media.transcode.video === false) return;
    if (this.stallMonitor.waiting(Date.now())) { void this.adapt(); return; }
    clearInterval(this.stuckTimer);
    this.stuckTimer = setInterval(() => {
      if (this.stallMonitor.stuck(Date.now())) { clearInterval(this.stuckTimer); void this.adapt(); }
    }, 500);
  };
  private adaptivePlaying = () => {
    clearInterval(this.stuckTimer);
    if (this.stallMonitor.playing(Date.now())) void this.adapt();
  };
  private async adapt() {
    const source = this.source, media = this.media;
    if (this.busy || this.destroyed || !source || !media?.transcode) return;
    const current = this.transcoding;
    const ceiling = current ? lowerCeiling(current) : Math.max(1000, Math.floor((media.transcode.bitrateKbps ?? 10000) * 0.6));
    if (!ceiling) return;
    this.stallMonitor.reset();
    this.streamOptions = { ...this.streamOptions, adaptiveKbps: ceiling };
    const environment = browserEnvironment(this.video);
    const reason = transcodeReason(media, source, this.streamOptions, environment, false) ?? (current ? current.reason : undefined);
    const plan = reason ? planTranscode(media, source, reason, this.streamOptions, environment) : undefined;
    if (!plan || plan.prefix === current?.prefix) return;
    console.info('[media playback]', { stage: 'adaptive-quality', height: plan.height, kbps: plan.kbps });
    this.status(tr('lowering_quality_for_the_connection'));
    const state = this.state();
    try { await this.replace(source, state.position, state.paused, plan); }
    catch (error) { if (!this.destroyed) this.onError(error instanceof Error ? error.message : String(error)); }
  }
  private transcodeCarriesAudio() { return this.transcoding?.audio !== undefined; }
  private hasMissingDecodedVideo(source: Source | undefined): boolean {
    if (!expectsVideoTrack(source)) return false;
    if (typeof this.video.videoWidth !== 'number' || typeof this.video.videoHeight !== 'number') return false;
    return this.video.videoWidth === 0 || this.video.videoHeight === 0;
  }
  /** The active transcode and what the Node reported about it, `null` for direct play. */
  transcodeState() { return this.transcoding ? { plan: this.transcoding, ...this.transcodeHeaders } : null; }
  /**
   * Quality, ceiling, HDR and audio choices. Reloads at the current position only when
   * the stream to request changes; a fallback transcode stays one (the original failed).
   */
  async setStreamOptions(options: Partial<TranscodeOptions>) {
    const changedCeiling = options.quality !== undefined || options.maxKbps !== undefined;
    this.streamOptions = { ...this.streamOptions, ...options, ...(changedCeiling ? { adaptiveKbps: undefined } : {}) };
    this.stallMonitor.reset();
    const source = this.source, media = this.media;
    if (!source || !media || this.busy) return;
    const environment = browserEnvironment(this.video);
    const unsupported = Boolean(unsupportedAudio(source, mime => this.video.canPlayType(mime)));
    const reason = transcodeReason(media, source, this.streamOptions, environment, unsupported);
    const current = this.transcoding;
    const target = reason ? planTranscode(media, source, reason, this.streamOptions, environment)
      : current?.reason === 'fallback' ? planTranscode(media, source, 'fallback', this.streamOptions, environment) : undefined;
    if ((target?.prefix ?? null) === (current?.prefix ?? null)) return;
    const state = this.state();
    await this.replace(source, state.position, state.paused, target ?? null);
  }
  /** Browser-side night mode / levelling; `false` when this playback cannot be processed. */
  setAudioEnhancement(mode: AudioEnhancement): boolean {
    this.enhancement = mode;
    return this.applyEnhancement();
  }
  private applyEnhancement(): boolean {
    if (this.enhancement === 'off' && !pageAudio.requiresSameOrigin(this.video)) return true;
    const element: HTMLMediaElement = this.externalAudio?.mediaElement() ?? this.video;
    return pageAudio.apply(element, this.enhancement);
  }
  private mediaError = () => {
    if(this.busy)return;
    this.video.pause();
    this.progressiveVideo?.destroy();this.progressiveVideo=undefined;
    this.externalAudio?.destroy(); this.externalAudio = undefined;
    const failedSource = this.source;
    this.source = undefined;
    const failedUrl = this.video.currentSrc || failedSource?.url || this.lastUrl;
    const initial = classifyMediaError(this.video.error?.code, { mime: failedSource?.mime, canPlayType: mime => this.video.canPlayType?.(mime) ?? '' });
    const detail = this.video.error?.message;
    // A Node that vanished mid-playback surfaces as a bare MediaError 2/4: ask the URL
    // itself (one byte, 3 s at most) before blaming the file. Playback is already
    // paused above, so this adds no playback delay; only the message waits.
    void refineFailure(initial, failedUrl).then(result => {
      if (this.destroyed) return;
      const failure = result instanceof PlaybackFailure ? result : initial;
      this.onError(detail && failure.kind === 'unknown' ? `${failure.message} ${detail}` : failure.message, failure.kind);
    });
  };
  private audioError = (message: string) => {
    if(this.source)message=tr('track', { value: this.source.language.toUpperCase(), audioTrackId: this.source.audioTrackId, message });
    this.pause();
    this.progressiveVideo?.destroy();this.progressiveVideo=undefined;
    this.externalAudio?.destroy(); this.externalAudio = undefined;
    this.source = undefined;
    this.onError(message);
  };
  state(): PlaybackState {
    return { position: this.video.currentTime, duration: this.video.duration, paused: this.video.paused && !this.externalAudio?.isBuffering(), volume: this.video.volume, speed: this.video.playbackRate };
  }
  async load(media: Media, initialAudioTrackId?: string, initialPosition: number | Promise<number> = 0) {
    this.media = media;
    this.subtitle = null;
    this.timeline.begin();
    const source = chooseSource(media, initialAudioTrackId);
    if (!source) throw new Error(tr('no_source_available_for_this_media'));
    try { await this.replace(source, initialPosition, true); }
    catch(error) {
      // Distinguish "bytes unreachable" from "bytes rejected by the decoder" before the
      // message reaches the viewer; skipped once the player is closed (cancellation).
      const refined = this.destroyed ? error : await refineFailure(error, this.lastUrl);
      throw withContext(refined, message => tr('track', { value: source.language.toUpperCase(), audioTrackId: source.audioTrackId, message }));
    }
  }
  private async prepareUrl(url: string) {
    const controller = new AbortController(); this.preparations.add(controller);
    this.status(tr('preparing_tracks_the_first_preparation_may'));
    const timeout = setTimeout(() => controller.abort(), 3610000);
    this.lastUrl = url;
    try {
      let response: Response;
      try { response = await fetch(url, { method: 'HEAD', signal: controller.signal }); }
      catch (cause) {
        if (this.destroyed || controller.signal.aborted) throw cause;
        throw new PlaybackFailure('network', failureMessage('network', 'preparation request'));
      }
      if (!response.ok) {
        let detail = response.headers?.get('x-media-preparation-error');
        if (!detail) {
          try {
            const body = await response.clone().json();
            if (body && typeof body.error === 'string') detail = body.error;
          } catch {}
        }
        const messages: Record<string, string> = {
          node_unavailable: tr('media_node_unavailable_or_disconnected'),
          node_revoked: tr('media_node_revoked'),
          asset_changed_rescan_required: tr('source_file_not_found_or_modified'),
          source_changed_rescan_required: tr('source_file_modified_on_disk_rescan'),
          preparation_busy: tr('the_media_node_is_already_preparing'),
          preparation_cache_limit_reached: tr('the_preparation_exceeds_the_media_node'),
          preparation_timeout: tr('the_preparation_exceeded_the_delay'),
          preparation_tool_or_source_unavailable: tr('ffmpeg_or_the_source_was_not'),
          unsupported_preparation: tr('the_media_node_cannot_prepare_this'),
          preparation_configuration_invalid: tr('the_media_node_s_preparation_configuration'),
          source_permission_denied: tr('failure_storage'),
          source_io_error: tr('failure_storage'),
          video_stream_capacity_reached: tr('simultaneous_video_stream_capacity_reached')
        };
        const hint = messages[detail ?? ''] ?? detail ?? tr('source_unavailable_incompatible_format_or');
        const classified = classifyHttp(response.status, detail);
        throw new PlaybackFailure(classified.kind === 'unknown' ? 'preparation' : classified.kind, tr('preparation_failed', { hint }), classified.detail);
      }
      this.timeline.mark('prepared');
    } finally { clearTimeout(timeout); this.preparations.delete(controller); }
    if (this.destroyed) throw new Error(tr('player_closed'));
  }
  /**
   * `forced`: a transcode chosen by the caller (`null` forces direct play); otherwise the
   * stream options and the source decide. Either way the whole stream is reloaded.
   */
  private async replace(requested: Source, position: number | Promise<number>, paused: boolean, forced?: TranscodePlan | null) {
    if (this.busy || this.destroyed) throw new Error(tr('player_unavailable_during_the_source_change'));
    const source = withClientAudio(this.media, requested, mime => this.video.canPlayType(mime));
    const unsupported=unsupportedAudio(source,mime=>this.video.canPlayType(mime));
    const media = this.media;
    const environment = browserEnvironment(this.video);
    const reason = media && forced === undefined ? transcodeReason(media, source, this.streamOptions, environment, Boolean(unsupported)) : undefined;
    const plan = forced ?? (media && reason ? planTranscode(media, source, reason, this.streamOptions, environment) : undefined);
    if (unsupported && !plan) {
      console.info('[media playback]',{stage:'capability-rejected',reason:'unsupported-audio',track: /^internal-(default|\d+)$/.test(source.audioTrackId) ? source.audioTrackId : 'external'});
      throw new Error(unsupported);
    }
    if (source.transcodeOnly && !source.clientAudio && !plan) throw new Error(tr('this_track_needs_transcoding_unavailable'));
    const previous = this.source;
    const segmented = Boolean(source.audioSegmentUrl && (source.clientAudio || SegmentedAudio.supported()));
    const audioUrl = segmented ? source.audioSegmentUrl! : source.externalAudioUrl;
    const independentSwitch = previous?.url === source.url && Boolean(audioUrl) && forced === undefined && !plan && !this.transcoding;
    let pausedForReplacement = false;
    let resumeReplacement = false;
    let replacementPauseRevision: number | undefined;
    const canTryProgressive = Boolean(source.videoStreamUrl && source.videoMime && Number.isFinite(source.durationSeconds) && source.durationSeconds! > 0 && ProgressiveVideo.supported(source.videoMime));
    if (audioUrl) assertSafeMediaUrl(audioUrl);
    this.busy = true;
    const createAudio = () => source.clientAudio
      ? new DecodedAudio(this.video, this.audioOffset, this.audioError, {duration: source.durationSeconds!, trackId: source.audioTrackId}, source.clientAudio, this.streamOptions.audioChannels === 'stereo')
      : segmented ? new SegmentedAudio(this.video, (source.audioOffsetSeconds ?? 0) + this.audioOffset, this.audioError, {mode: source.audioSegmentMode, duration: source.durationSeconds, trackId: source.audioTrackId})
      : new ExternalAudio(this.video, (source.audioOffsetSeconds ?? 0) + this.audioOffset, this.audioError);
    // Keep the current presentation running while the replacement audio is
    // prepared. A cold Node preparation must not freeze an otherwise healthy
    // video; the commit below still aligns both clocks before resuming.
    if (!independentSwitch) { this.pause(); pausedForReplacement = true; }
    try {
      if (source.prepare && !plan) {
        if (!source.videoStreamUrl && source.prepareVideo !== false && previous?.url !== source.url) await this.prepareUrl(source.url);
        if (!segmented && source.externalAudioUrl) await this.prepareUrl(source.externalAudioUrl);
      }
      // Independent Opus track switch: keep the same video element, URL and timeline.
      if (independentSwitch) {
        const candidate = createAudio();
        this.pendingAudio = candidate;
        try {
          this.status(`Chargement audio ${source.language.toUpperCase()} (${source.audioTrackId})${segmented ? ' par segments' : ''}…`);
          await candidate.load(audioUrl!, false);
          if (this.destroyed) throw new Error(tr('player_closed'));
          resumeReplacement = !this.state().paused;
          this.pause(); pausedForReplacement = true;
          replacementPauseRevision = this.pauseRevision;
          // The video may have advanced during preparation. Buffer at its
          // current position before discarding the previous usable track.
          await candidate.bufferForPlayback();
          if (this.destroyed) throw new Error(tr('player_closed'));
          // Validate the candidate and commit synchronously: a preparation
          // failure queued as buffering resolved must retain the old track.
          candidate.assertReady();
          this.externalAudio?.destroy();
          this.externalAudio = candidate;
          candidate.activate();
          this.source = source;
          this.applyEnhancement();
          if (resumeReplacement && replacementPauseRevision === this.pauseRevision) await this.play();
        } catch (error) {
          // Once committed, this is the current source. A rejected play()
          // leaves it paused and retryable rather than pointing at destroyed audio.
          if (this.externalAudio !== candidate) candidate.destroy();
          throw error;
        }
        finally { if (this.pendingAudio === candidate) this.pendingAudio = undefined; }
        return;
      }
    } catch (error) {
      for(const controller of this.preparations)controller.abort();
      try {
        // A rejected candidate must restore the presentation, not just retain its URL.
        const resumePrevious = independentSwitch
          ? resumeReplacement && replacementPauseRevision === this.pauseRevision
          : !paused;
        if (!this.destroyed && previous && this.source === previous && pausedForReplacement && resumePrevious) {
          try { await this.play(); }
          catch (resumeError) {
            throw new Error(`${error instanceof Error ? error.message : String(error)} Ancienne piste conservée mais reprise impossible : ${resumeError instanceof Error ? resumeError.message : String(resumeError)}`);
          }
        }
        throw error;
      } finally { this.busy = false; }
    }
    finally { if (this.source === source) this.busy = false; }
    this.source = undefined;
    const { volume, speed } = this.state();
    this.video.pause();
    this.progressiveVideo?.destroy();this.progressiveVideo=undefined;
    this.externalAudio?.destroy(); this.externalAudio = undefined;
    this.clearStall();
    // Hide obsolete captions before the new resource is ready.
    this.removeNativeSubtitles();
    this.transcoding = undefined; this.transcodeHeaders = undefined;
    const nowSecs = Math.floor(Date.now() / 1000);
    const hasFreshDirect = Boolean(
      source.directUrl && (!source.tokenExpiresAt || source.tokenExpiresAt > nowSecs + 5)
    );
    const sameOriginOnly = pageAudio.requiresSameOrigin(this.video);
    const primaryUrl = hasFreshDirect && source.directUrl && !sameOriginOnly ? source.directUrl : source.url;
    const fallbackUrl =
      hasFreshDirect && !sameOriginOnly && (source.relayUrl ?? source.url) !== primaryUrl
        ? (source.relayUrl ?? source.url)
        : undefined;

    const loadCandidate = (candidateUrl: string, timeoutMs=10000) =>
      new Promise<void>((resolve, reject) => {
        let settled = false;
        let timer: ReturnType<typeof setTimeout>;
        const finish = (error?: Error) => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          this.video.removeEventListener('loadedmetadata', metadata);
          this.video.removeEventListener('seeked', seeked);
          this.video.removeEventListener('error', failed);
          this.cancel = undefined;
          if (error) {
            console.info('[media playback]',{stage:metadataReceived ? (awaitingSeek ? 'seek-failed' : 'progress-failed') : 'metadata-failed',networkState:this.video.networkState,readyState:this.video.readyState,mediaError:this.video.error?.code ?? null,requestedPosition:awaitingSeek ? seekTarget : null,actualPosition:this.video.currentTime,seeking:this.video.seeking});
            reject(error);
          }
          else resolve();
        };
        let awaitingSeek = false;
        let seekTarget = 0;
        const seeked = () => { if (awaitingSeek && !this.video.seeking && Math.abs(this.video.currentTime - seekTarget) <= .25) finish(); };
        let metadataReceived = false;
        const metadata = () => {
          if (metadataReceived) return;
          metadataReceived = true;
          this.timeline.mark('metadata');
          // The direct-node connection deadline must not consume the separate
          // saved-progress and media-seek budgets on slow storage or networks.
          armTimeout(10000);
          this.video.volume = volume;
          this.video.playbackRate = speed;
          // Resolve saved progress alongside metadata, before audio windows load.
          // Starting segmented audio at zero then seeking copied two windows and
          // raced the startup buffer against the newly requested window.
          void Promise.resolve(position).then(position => {
            if (settled || this.destroyed) return;
            const target = Number.isFinite(position) ? Math.max(0, Math.min(position, Math.max(0, this.video.duration - 0.05))) : 0;
            if (target > 0 && Math.abs(this.video.currentTime - target) > .001) { seekTarget = target; awaitingSeek = true; armTimeout(10000); this.video.currentTime = target; }
            else finish();
          }, error => finish(error instanceof Error ? error : new Error(String(error))));
        };
        const failed = () => {
          const classified = classifyMediaError(this.video.error?.code, { mime: source.mime, canPlayType: mime => this.video.canPlayType?.(mime) ?? '' });
          finish(classified.kind === 'unknown'
            ? new PlaybackFailure('unknown', tr('source_unreadable_network_container_or_codec', { value: source.language.toUpperCase() }), classified.detail)
            : classified);
        };
        const armTimeout = (milliseconds: number) => {
          clearTimeout(timer);
          const stage = !metadataReceived ? tr('when_reading_the_metadata') : awaitingSeek ? 'de seek' : 'de chargement de la position';
          timer = setTimeout(() => {
            const actual = Number.isFinite(this.video.currentTime) ? this.video.currentTime.toFixed(2) : 'indisponible';
            const detail = awaitingSeek
              ? tr('requested_position_s_reached_s_seeking', { value: seekTarget.toFixed(2), actual, seeking: String(this.video.seeking) })
              : metadataReceived ? tr('resume_position_unavailable') : tr('container_index_or_video_data_not');
            finish(new (awaitingSeek ? VideoSeekTimeoutError : Error)(`Délai ${stage} expiré après ${milliseconds / 1000} s (networkState=${this.video.networkState}, readyState=${this.video.readyState}, MediaError=${this.video.error?.code ?? 'aucune'}). ${detail} Cause non déterminée ; consulter les diagnostics HTTP du navigateur et du Media Node.`));
          }, milliseconds);
        };
        armTimeout(timeoutMs);
        this.cancel = () => finish(new Error(tr('player_closed')));
        this.video.addEventListener('loadedmetadata', metadata);
        this.video.addEventListener('seeked', seeked);
        this.video.addEventListener('error', failed);
        this.lastUrl = candidateUrl;
        this.video.src = assertSafeMediaUrl(candidateUrl);
        this.video.load();
      });

    const loadVideo = async (url: string, timeoutMs: number) => {
      await loadCandidate(url, timeoutMs);
      this.timeline.mark('video-ready');
      if (source.preparedVideoUrl || source.videoStreamUrl || this.hasMissingDecodedVideo(source)) {
        // Matroska acceptance must include decoded data at the requested position,
        // not just a MIME hint or a successful container metadata parse.
        const probe = new AbortController(); this.preparations.add(probe);
        try { await waitForStartupBuffer(this.video, probe.signal); }
        finally { this.preparations.delete(probe); }
      }
      if (this.hasMissingDecodedVideo(source)) {
        throw missingDecodedVideoFailure(source);
      }
    };

    try {
      // Load independent, already-prepared Ogg audio while video metadata arrives.
      // Keep it inactive until both resources are ready; segmented Opus needs the
      // video's duration/index and retains its ordered initialization.
      let audioLoading: Promise<void> | undefined;
      // A transcode that carries the chosen track replaces the separate audio element.
      const separateAudio = Boolean(source.externalAudioUrl || source.clientAudio) && plan?.audio === undefined;
      if (separateAudio && segmented && Number.isFinite(source.durationSeconds) && source.durationSeconds! > 0) {
        const audio = createAudio() as SegmentedAudio;
        this.externalAudio = audio;
        audioLoading = audio.preload(audioUrl!, position);
        void audioLoading.catch(() => {});
      } else if (separateAudio && !segmented) {
        this.externalAudio = createAudio();
        audioLoading = this.externalAudio.load(audioUrl!, false, undefined, position);
        void audioLoading.catch(() => {});
      }
      const startTranscode = async (chosen: TranscodePlan) => {
        const offer = media?.transcode;
        if (!offer) throw new Error(tr('this_track_needs_transcoding_unavailable'));
        this.status(chosen.height ? tr('transcoding_to_quality', { height: chosen.height }) : tr('converting_the_audio_track'));
        if (chosen.audio !== undefined && this.externalAudio) { this.externalAudio.destroy(); this.externalAudio = undefined; audioLoading = undefined; }
        const onStreamError = (message: string, kind?: PlaybackFailureKind) => {
          this.pause();this.externalAudio?.destroy();this.externalAudio=undefined;this.progressiveVideo?.destroy();this.progressiveVideo=undefined;this.source=undefined;this.transcoding=undefined;this.onError(message, kind);
        };
        const stream = new ProgressiveVideo(this.video, chosen.prefix, offer.durationSeconds, chosen.mime, onStreamError);
        this.progressiveVideo = stream;
        try { await Promise.race([Promise.all([stream.load(position), loadCandidate(stream.url)]), stream.failure]); stream.activate(); }
        catch (error) { this.cancel?.(); stream.destroy(); if (this.progressiveVideo === stream) this.progressiveVideo = undefined; throw error; }
        this.transcoding = chosen;
        this.transcodeHeaders = stream.headers;
        console.info('[media playback]', { stage: 'transcode', reason: chosen.reason, height: chosen.height, kbps: chosen.kbps, flags: chosen.flags, ...stream.headers });
      };
      if (plan) await startTranscode(plan);
      else try {
      try {
        this.status(tr('loading_the_video'));
        try {
          await loadVideo(primaryUrl, fallbackUrl ? 2500 : 10000);
        } catch (primaryErr) {
          if (fallbackUrl && !this.destroyed) {
            this.status(tr('loading_the_video'));
            await loadVideo(fallbackUrl,7500);
          } else if (primaryErr instanceof VideoSeekTimeoutError && !canTryProgressive && !source.preparedVideoUrl && !this.destroyed) {
            this.status(tr('resuming_video_loading_after_an_interruption'));
            await loadVideo(primaryUrl, 10000);
          } else {
            throw primaryErr;
          }
        }
      } catch (originalError) {
        if (this.destroyed) throw originalError;
        if(canTryProgressive && source.videoStreamUrl && source.videoMime) {
          this.status(tr('original_video_not_playable_progressive'));
          const progressive=new ProgressiveVideo(this.video,source.videoStreamUrl,source.durationSeconds!,source.videoMime,(message, kind)=>{
            this.pause();this.externalAudio?.destroy();this.externalAudio=undefined;this.progressiveVideo?.destroy();this.progressiveVideo=undefined;this.source=undefined;this.onError(message, kind);
          });
          this.progressiveVideo=progressive;
          try {await Promise.race([Promise.all([progressive.load(position),loadCandidate(progressive.url)]),progressive.failure]);progressive.activate();}
          catch(error){
            this.cancel?.();progressive.destroy();if(this.progressiveVideo===progressive)this.progressiveVideo=undefined;
            if(source.preparedVideoUrl && !this.destroyed) {
              console.warn('[media playback] Progressive video failed, falling back to prepared remux:', error);
              this.status(tr('progressive_playback_unavailable_preparing'));
              await this.prepareUrl(source.preparedVideoUrl);
              await loadCandidate(source.preparedVideoUrl);
            } else {
              throw error;
            }
          }
        } else {
          if(!source.preparedVideoUrl) {
            if(source.videoStreamUrl)throw new PlaybackFailure('codec', `La lecture vidéo progressive n’est pas disponible pour ce navigateur ou ce descripteur (${source.videoMime??'codec MSE absent'}). Aucun remux intégral automatique.`);
            throw originalError;
          }
          this.status(tr('original_video_not_playable_in_this'));
          await this.prepareUrl(source.preparedVideoUrl);
          await loadCandidate(source.preparedVideoUrl);
        }
      }
      } catch (directError) {
        // Last resort before reporting: let the server convert what this browser rejected.
        const fallback = !this.destroyed && media ? planTranscode(media, source, 'fallback', this.streamOptions, environment) : undefined;
        if (!fallback) throw directError;
        console.warn('[media playback] Original and packet-copy playback failed, transcoding:', directError);
        try { await startTranscode(fallback); }
        catch (transcodeError) {
          console.warn('[media playback] Fallback transcoding failed:', transcodeError);
          throw directError;
        }
      }
      this.source = source;
      if (separateAudio && !this.transcodeCarriesAudio()) {
        this.status(`Chargement audio ${source.language.toUpperCase()} (${source.audioTrackId})${segmented ? ' par segments' : ''}…`);
        if (audioLoading) {
          await audioLoading;
          if (this.destroyed) throw new Error(tr('player_closed'));
          this.timeline.mark('audio-ready');
          this.externalAudio?.activate();
        } else {
          this.externalAudio = createAudio();
          await this.externalAudio.load(audioUrl!);
        }
      }
      await this.selectSubtitle(this.subtitle);
      this.applyEnhancement();
      if (!paused) await this.play();
    } catch (error) {
      this.video.pause();
      this.progressiveVideo?.destroy();this.progressiveVideo=undefined;
      this.externalAudio?.destroy(); this.externalAudio = undefined;
      this.source = undefined;
      throw error;
    } finally { this.busy = false; }
  }
  async selectAudio(id: string) {
    const source = this.media?.sources.find(s => s.audioTrackId === id);
    if (!source) throw new Error(tr('audio_track_missing_no_automatic_replacement'));
    if (source.id === this.source?.id) return;
    const state = this.state();
    const previous = this.source;
    try { await this.replace(source, state.position, state.paused); }
    catch(error) {
      const contextual = withContext(error, message => tr('track', { value: source.language.toUpperCase(), audioTrackId: source.audioTrackId, message }));
      if (!this.destroyed && !this.busy && previous && this.source === previous && this.state().paused === state.paused) throw new AudioSelectionRetainedError(contextual.message);
      throw contextual;
    }
  }
  private removeNativeSubtitles() {
    this.video.querySelectorAll('track').forEach(track => {
      // Disable before detaching: Chromium can retain the last native cue on
      // a paused frame, including underneath a new libass canvas.
      track.track.mode = 'disabled';
      track.remove();
    });
  }
  async selectSubtitle(id: string | null) {
    const revision = ++this.subtitleRevision;
    this.subtitleAbort?.abort();
    const subtitleController = new AbortController();
    this.subtitleAbort = subtitleController;
    this.subtitle = id;
    const previousAss = this.ass; this.ass = undefined;
    if (previousAss) await previousAss.destroy().catch(() => {});
    if (this.destroyed || revision !== this.subtitleRevision) return;
    this.removeNativeSubtitles();
    const subtitle = id === null ? undefined : this.media?.subtitles.find(s => s.id === id);
    if (id !== null && !subtitle) throw new Error(tr('subtitles_unavailable'));
    // Bitmaps the browser cannot draw (VobSub, DVB, PGS without canvas) are burnt in.
    const [, { PgsRenderer }] = await Promise.all([
      subtitle?.image === 'pgs' && subtitle.url.includes('/prepared/') ? this.prepareUrl(subtitle.url) : Promise.resolve(),
      subtitle?.image === 'pgs' ? import('./pgs') : Promise.resolve({ PgsRenderer: undefined })
    ]);
    if (this.destroyed || revision !== this.subtitleRevision) return;
    const needsBurn = subtitle?.image === 'burn' || (subtitle?.image === 'pgs' && !PgsRenderer?.supported());
    const burn = needsBurn ? subtitle?.burnIndex ?? undefined : undefined;
    if (needsBurn && burn === undefined) throw new Error(tr('these_subtitles_need_transcoding'));
    if (burn !== this.streamOptions.burnSubtitle) {
      this.streamOptions = { ...this.streamOptions, burnSubtitle: burn };
      if (this.source && !this.busy) {
        // The reload re-selects this subtitle itself (and bumps the revision).
        await this.setStreamOptions({ burnSubtitle: burn });
        if (this.destroyed || revision !== this.subtitleRevision) return;
        if (burn !== undefined && this.transcoding?.subtitle === undefined) throw new Error(tr('these_subtitles_need_transcoding'));
      }
    }
    if (!subtitle || burn !== undefined) return;
    if (subtitle.image === 'pgs' && PgsRenderer) {
      const renderer = await PgsRenderer.create(this.video, assertSafeMediaUrl(subtitle.url), this.subtitleOffset, subtitleController.signal);
      if (this.destroyed || revision !== this.subtitleRevision) { await renderer.destroy(); return; }
      this.ass = renderer;
      return;
    }
    if (subtitle.assUrl && typeof OffscreenCanvas !== 'undefined' && typeof Worker !== 'undefined' && typeof WebAssembly !== 'undefined') {
      try {
        const [, { createAssRenderer }] = await Promise.all([
          subtitle.assUrl.includes('/prepared/') ? this.prepareUrl(subtitle.assUrl) : Promise.resolve(),
          import('./ass-renderer')
        ]);
        if (this.destroyed || revision !== this.subtitleRevision) return;
        const renderer = await createAssRenderer(this.video, assertSafeMediaUrl(subtitle.assUrl), this.subtitleOffset);
        if (this.destroyed || revision !== this.subtitleRevision) { await renderer.destroy(); return; }
        this.ass = renderer;
        return;
      } catch {
        if (this.destroyed || revision !== this.subtitleRevision) return;
        this.status(tr('ass_rendering_unavailable_on_this_client'));
      }
    }
    const track = document.createElement('track');
    track.kind = 'subtitles'; track.label = subtitle.label; track.srclang = subtitle.language;
    track.addEventListener('load', () => {
      // Keep text above the custom controls instead of under their gradient.
      for (const cue of Array.from(track.track.cues ?? [])) {
        this.cueTimes.set(cue, [cue.startTime, cue.endTime]);
        this.shiftCue(cue);
        if (typeof VTTCue !== 'undefined' && cue instanceof VTTCue) { cue.snapToLines = false; cue.line = this.subtitleLine; }
      }
    }, { once: true });
    track.addEventListener('error', () => this.onError(tr('failed_to_load_the_webvtt_subtitles')), { once: true });
    if (subtitle.url.includes('/prepared/')) await this.prepareUrl(subtitle.url);
    if (this.destroyed || revision !== this.subtitleRevision) return;
    track.src = assertSafeMediaUrl(subtitle.url);
    this.video.append(track);
    track.track.mode = 'showing';
  }
  async play() {
    if (!this.source || this.destroyed) throw new Error(tr('source_interrupted_or_unavailable_reload_the'));
    this.startup?.abort();
    const startup = new AbortController(); this.startup = startup;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await Promise.race([(async () => {
        this.status(tr('buffering'));
        await Promise.all([waitForStartupBuffer(this.video, startup.signal), this.externalAudio?.bufferForPlayback()]);
        if (startup.signal.aborted || this.destroyed) throw new Error(tr('start_cancelled'));
        if (this.hasMissingDecodedVideo(this.source)) {
          throw missingDecodedVideoFailure(this.source);
        }
        this.timeline.mark('buffered');
        this.watchFirstOutput();
        // Wait until video leaves seeking/buffering before starting independent audio.
        // Otherwise its waiting event can cancel the pending audio play promise.
        await this.video.play();
        if (startup.signal.aborted || this.destroyed) throw new Error(tr('start_cancelled'));
        this.timeline.mark('play-resolved');
        if (this.enhancement !== 'off') pageAudio.resume();
        if (this.externalAudio) {
          await this.externalAudio.play();
          if (startup.signal.aborted || this.destroyed) throw new Error(tr('start_cancelled'));
          this.timeline.mark('first-audio', 'audio-element');
        }
      })(), new Promise<never>((_, reject) => {
        timer = setTimeout(() => {
          if (!this.destroyed && this.startup === startup) this.video.pause();
          reject(new Error(tr('playback_start_timed_out_after_10')));
        }, 10000);
      })]);
    } catch (error) { if (!this.destroyed && this.startup === startup) this.pause(); throw error; }
    finally { clearTimeout(timer); if (this.startup === startup) this.startup = undefined; }
  }
  // First picture and first sound are separate signals. A track living inside the video
  // element has no audio event of its own: the media clock moving is the available proxy.
  private watchFirstOutput() {
    for (const stop of this.startupObservers) stop();
    let frameSeen = false;
    this.startupObservers = [observeFirstFrame(this.video, () => { frameSeen = true; this.timeline.mark('first-frame'); })];
    if (!this.externalAudio) {
      this.startupObservers.push(observeClockAdvance(this.video, this.video.currentTime, () => this.timeline.mark('first-audio', 'media-clock')));
    }
    if (expectsVideoTrack(this.source) && typeof this.video.getVideoPlaybackQuality === 'function') {
      const startTime = this.video.currentTime;
      const source = this.source;
      const checkFrames = () => {
        if (frameSeen || this.destroyed || this.busy || this.video.paused) return;
        if (typeof document !== 'undefined' && document.hidden) return;
        if (this.video.currentTime - startTime < 1.5) return;
        const quality = this.video.getVideoPlaybackQuality();
        if (quality.totalVideoFrames === 0) {
          this.video.removeEventListener('timeupdate', checkFrames);
          const failure = missingDecodedVideoFailure(source);
          this.pause();
          this.progressiveVideo?.destroy(); this.progressiveVideo = undefined;
          this.externalAudio?.destroy(); this.externalAudio = undefined;
          this.source = undefined;
          this.onError(failure.message, failure.kind);
        }
      };
      this.video.addEventListener('timeupdate', checkFrames);
      this.startupObservers.push(() => this.video.removeEventListener('timeupdate', checkFrames));
    }
    // Chromium and Firefox drop an audio track they cannot decode and keep playing the
    // picture: without this check the film runs silently with no error at all.
    const audioInVideo = !this.externalAudio && (this.transcoding ? this.transcoding.audio !== undefined : !this.progressiveVideo);
    if (audioInVideo && selectedAudioTracks(this.source).length && decodedAudio(this.video) !== undefined) {
      const startTime = this.video.currentTime;
      const source = this.source;
      const checkAudio = () => {
        if (this.destroyed || this.busy || this.video.paused || this.source !== source) return;
        if (this.video.currentTime - startTime < 3) return;
        this.video.removeEventListener('timeupdate', checkAudio);
        if (decodedAudio(this.video)) return;
        console.info('[media playback]', { stage: 'audio-not-decoded', track: source?.audioTrackId });
        // The browser claimed this codec without having its decoder: use this device's own.
        const decoded = source && !this.transcoding ? withClientAudio(this.media, source, () => '', true) : source;
        if (decoded && decoded !== source) {
          void this.replace(decoded, this.video.currentTime, false).catch(error => {
            if (!this.destroyed) this.onError(error instanceof Error ? error.message : String(error));
          });
          return;
        }
        const failure = missingDecodedAudioFailure(source);
        this.pause();
        this.progressiveVideo?.destroy(); this.progressiveVideo = undefined;
        this.source = undefined;
        this.onError(failure.message, failure.kind);
      };
      this.video.addEventListener('timeupdate', checkAudio);
      this.startupObservers.push(() => this.video.removeEventListener('timeupdate', checkAudio));
    }
  }
  pause() { this.pauseRevision++; this.startup?.abort(); this.externalAudio?.pause(); this.pendingAudio?.pause(); this.video.pause(); clearInterval(this.stuckTimer); }
  seek(position: number) {
    if (!Number.isFinite(position)) return;
    const duration = Number.isFinite(this.video.duration) && this.video.duration > 0 ? this.video.duration : (this.source?.durationSeconds ?? 0);
    this.video.currentTime = Math.max(0, Math.min(position, duration));
  }
  setVolume(volume: number) { this.video.volume = Math.max(0, Math.min(1, volume)); }
  setAudioOffset(seconds: number) {
    if (!Number.isFinite(seconds) || Math.abs(seconds) > 30) return;
    this.audioOffset = seconds;
    this.externalAudio?.setOffset(seconds + (this.source?.audioOffsetSeconds ?? 0));
  }
  private shiftCue(cue: TextTrackCue) {
    const times = this.cueTimes.get(cue);
    if (!times) return;
    cue.startTime = Math.max(0, times[0] + this.subtitleOffset);
    cue.endTime = Math.max(cue.startTime + .001, times[1] + this.subtitleOffset);
  }
  setSubtitleOffset(seconds: number) {
    if (!Number.isFinite(seconds) || Math.abs(seconds) > 30) return;
    this.subtitleOffset = seconds;
    if (this.ass) this.ass.timeOffset = -seconds;
    for (const track of Array.from(this.video.textTracks)) for (const cue of Array.from(track.cues ?? [])) this.shiftCue(cue);
  }
  setSubtitlePosition(line: number) {
    if (!Number.isFinite(line) || line < 50 || line > 100) return;
    this.subtitleLine = line;
    for (const track of Array.from(this.video.textTracks)) for (const cue of Array.from(track.cues ?? [])) {
      if (typeof VTTCue !== 'undefined' && cue instanceof VTTCue) { cue.snapToLines = false; cue.line = line; }
    }
  }
  /** The speeds of the menu, and the slight ones that realign a screen with its group. */
  setSpeed(speed: number) { if ([0.5, 1, 1.5, 2].includes(speed) || (speed >= 0.9 && speed <= 1.1)) this.video.playbackRate = speed; }
  destroy() {
    this.destroyed = true;
    this.subtitleAbort?.abort();
    for (const stop of this.startupObservers) stop();
    this.startupObservers = [];
    if (this.ass) { void this.ass.destroy().catch(() => {}); this.ass = undefined; }
    this.startup?.abort();
    for(const controller of this.preparations)controller.abort();this.preparations.clear();
    this.cancel?.();
    this.pendingAudio?.destroy(); this.pendingAudio = undefined;
    this.progressiveVideo?.destroy();this.progressiveVideo=undefined;
    this.clearStall();
    this.externalAudio?.destroy(); this.externalAudio = undefined;
    this.video.removeEventListener('error', this.mediaError);
    this.video.removeEventListener('waiting', this.stalled);
    this.video.removeEventListener('stalled', this.stalled);
    this.video.removeEventListener('playing', this.clearStall);
    this.video.removeEventListener('pause', this.clearStall);
    this.video.removeEventListener('seeking', this.seeking);
    this.video.removeEventListener('seeked', this.seeked);
    this.video.removeEventListener('waiting', this.adaptiveWaiting);
    this.video.removeEventListener('playing', this.adaptivePlaying);
    clearInterval(this.stuckTimer);
    this.transcoding = undefined;
    this.video.pause(); this.video.removeAttribute('src'); this.video.load();
  }
}
