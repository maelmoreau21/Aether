// Cinema audio (AC-3, E-AC-3, DTS, TrueHD) to FLAC, on FFmpeg's libavcodec.
// Compiled to decoder.wasm by scripts/build-audio-decoder.sh; driven by worker.ts.
//
// One window at a time: audio_open, audio_decode per packet, then audio_window once to
// trim the decoded samples to the window and audio_encode until it returns 0.
#include <libavcodec/avcodec.h>
#include <libavutil/channel_layout.h>
#include <libavutil/log.h>
#include <libavutil/mem.h>
#include <libavutil/opt.h>
#include <math.h>
#include <string.h>

#define MAX_CHANNELS 8

static AVCodecContext *decoder, *encoder;
static AVFrame *frame, *block;
static AVPacket *packet, *encoded;
static float *pcm; // interleaved
static int samples, capacity, channels, rate, want_stereo;
static int window_start, window_length, cursor;

__attribute__((export_name("audio_close"))) void audio_close(void) {
  avcodec_free_context(&decoder);
  avcodec_free_context(&encoder);
  av_frame_free(&frame);
  av_frame_free(&block);
  av_packet_free(&packet);
  av_packet_free(&encoded);
  av_freep(&pcm);
  samples = capacity = channels = rate = cursor = 0;
}

__attribute__((export_name("audio_alloc"))) void *audio_alloc(int size) {
  // FFmpeg readers may look past the end of a packet.
  return av_mallocz((size_t)size + AV_INPUT_BUFFER_PADDING_SIZE);
}
__attribute__((export_name("audio_free"))) void audio_free(void *pointer) { av_free(pointer); }

// codec: 0 AC-3, 1 E-AC-3, 2 DTS, 3 TrueHD. channel_count and sample_rate keep the format
// of the previous windows (0: take the stream's own).
__attribute__((export_name("audio_open"))) int audio_open(int codec, int stereo, int channel_count, int sample_rate) {
  static const enum AVCodecID ids[] = {AV_CODEC_ID_AC3, AV_CODEC_ID_EAC3, AV_CODEC_ID_DTS, AV_CODEC_ID_TRUEHD};
  if (codec < 0 || codec > 3) return -1;
  av_log_set_level(AV_LOG_QUIET);
  audio_close();
  const AVCodec *implementation = avcodec_find_decoder(ids[codec]);
  if (!implementation || !(decoder = avcodec_alloc_context3(implementation))) return -2;
  frame = av_frame_alloc();
  block = av_frame_alloc();
  packet = av_packet_alloc();
  encoded = av_packet_alloc();
  if (!frame || !block || !packet || !encoded) return -3;
  want_stereo = stereo;
  channels = channel_count;
  rate = sample_rate;
  // The decoders know the downmix levels stored in the stream; a codec that ignores the
  // request is mixed by store() below.
  if (stereo) av_opt_set(decoder, "downmix", "stereo", AV_OPT_SEARCH_CHILDREN);
  return avcodec_open2(decoder, implementation, NULL) < 0 ? -4 : 0;
}

static float sample(const AVFrame *f, int channel, int index) {
  switch (f->format) {
  case AV_SAMPLE_FMT_FLTP: return ((const float *)f->extended_data[channel])[index];
  case AV_SAMPLE_FMT_S32P: return ((const int32_t *)f->extended_data[channel])[index] * (1.f / 2147483648.f);
  case AV_SAMPLE_FMT_S16P: return ((const int16_t *)f->extended_data[channel])[index] * (1.f / 32768.f);
  case AV_SAMPLE_FMT_S32: return ((const int32_t *)f->extended_data[0])[index * f->ch_layout.nb_channels + channel] * (1.f / 2147483648.f);
  case AV_SAMPLE_FMT_S16: return ((const int16_t *)f->extended_data[0])[index * f->ch_layout.nb_channels + channel] * (1.f / 32768.f);
  default: return 0;
  }
}

// Left/right gains of one speaker, before normalization.
static void gains(enum AVChannel speaker, float *left, float *right) {
  const float half = 0.70710678f;
  switch (speaker) {
  case AV_CHAN_FRONT_LEFT: case AV_CHAN_STEREO_LEFT: *left = 1, *right = 0; break;
  case AV_CHAN_FRONT_RIGHT: case AV_CHAN_STEREO_RIGHT: *left = 0, *right = 1; break;
  case AV_CHAN_FRONT_CENTER: *left = *right = half; break;
  case AV_CHAN_LOW_FREQUENCY: case AV_CHAN_LOW_FREQUENCY_2: *left = *right = 0; break;
  case AV_CHAN_BACK_CENTER: *left = *right = .5f; break;
  case AV_CHAN_SIDE_LEFT: case AV_CHAN_BACK_LEFT: case AV_CHAN_FRONT_LEFT_OF_CENTER:
  case AV_CHAN_WIDE_LEFT: case AV_CHAN_TOP_FRONT_LEFT: case AV_CHAN_TOP_BACK_LEFT: *left = half, *right = 0; break;
  case AV_CHAN_SIDE_RIGHT: case AV_CHAN_BACK_RIGHT: case AV_CHAN_FRONT_RIGHT_OF_CENTER:
  case AV_CHAN_WIDE_RIGHT: case AV_CHAN_TOP_FRONT_RIGHT: case AV_CHAN_TOP_BACK_RIGHT: *left = 0, *right = half; break;
  default: *left = *right = 0;
  }
}

// FLAC fixes the meaning of each channel count. These FFmpeg layouts share its order.
static int flac_order(const AVChannelLayout *layout) {
  static const uint64_t masks[] = {AV_CH_LAYOUT_MONO, AV_CH_LAYOUT_STEREO, AV_CH_LAYOUT_SURROUND, AV_CH_LAYOUT_QUAD,
    AV_CH_LAYOUT_2_2, AV_CH_LAYOUT_5POINT0, AV_CH_LAYOUT_5POINT0_BACK, AV_CH_LAYOUT_5POINT1, AV_CH_LAYOUT_5POINT1_BACK,
    AV_CH_LAYOUT_6POINT1, AV_CH_LAYOUT_7POINT1};
  for (size_t i = 0; i < sizeof masks / sizeof *masks; i++)
    if (av_channel_layout_subset(layout, masks[i]) == masks[i] && layout->nb_channels == __builtin_popcountll(masks[i])) return 1;
  return 0;
}

static int reserve(int count) {
  if (samples + count <= capacity) return 0;
  const int grown = FFMAX(capacity * 2, samples + FFMAX(count, 48000));
  float *moved = av_realloc_array(pcm, grown, sizeof(float) * channels);
  if (!moved) return -12;
  pcm = moved;
  capacity = grown;
  return 0;
}

static int store(void) {
  const int from = frame->ch_layout.nb_channels;
  if (from < 1 || frame->sample_rate < 1) return -10;
  const int mix = from > 2 && (want_stereo || from > MAX_CHANNELS || !flac_order(&frame->ch_layout));
  const int to = mix ? 2 : from;
  if (!channels) {
    channels = to;
    rate = frame->sample_rate;
  }
  if (rate != frame->sample_rate) return -11;
  if (reserve(frame->nb_samples) < 0) return -12;
  float *out = pcm + (size_t)samples * channels;
  float left[64] = {0}, right[64] = {0}, sum_left = 0, sum_right = 0;
  if (mix || to != channels) {
    for (int c = 0; c < from && c < 64; c++) {
      gains(av_channel_layout_channel_from_index(&frame->ch_layout, c), &left[c], &right[c]);
      sum_left += left[c];
      sum_right += right[c];
    }
    const float scale = 1 / FFMAX(1, FFMAX(sum_left, sum_right));
    for (int c = 0; c < from && c < 64; c++) left[c] *= scale, right[c] *= scale;
  }
  for (int i = 0; i < frame->nb_samples; i++) {
    if (!mix && to == channels) {
      for (int c = 0; c < channels; c++) *out++ = sample(frame, c, i);
    } else {
      // Also reached when the layout changes mid-film (an advert, a 2.0 passage): the
      // film keeps its first layout and receives the front pair.
      float l = 0, r = 0;
      for (int c = 0; c < from && c < 64; c++) {
        const float value = sample(frame, c, i);
        l += value * left[c];
        r += value * right[c];
      }
      if (channels == 1) *out++ = (l + r) / 2;
      else {
        *out++ = l;
        *out++ = r;
        for (int c = 2; c < channels; c++) *out++ = 0;
      }
    }
  }
  samples += frame->nb_samples;
  return 0;
}

// Decodes one packet. A damaged packet is skipped: the caller sees fewer samples.
__attribute__((export_name("audio_decode"))) int audio_decode(uint8_t *data, int size) {
  if (!decoder) return -1;
  packet->data = data;
  packet->size = size;
  if (avcodec_send_packet(decoder, packet) < 0) return 0;
  const int before = samples;
  while (avcodec_receive_frame(decoder, frame) >= 0) {
    const int error = store();
    av_frame_unref(frame);
    if (error < 0) return error;
  }
  return samples - before;
}

// Silence for packets missing from the source.
__attribute__((export_name("audio_pad"))) int audio_pad(int count) {
  if (!channels || count < 0 || reserve(count) < 0) return -12;
  memset(pcm + (size_t)samples * channels, 0, sizeof(float) * channels * count);
  samples += count;
  return 0;
}

__attribute__((export_name("audio_rate"))) int audio_rate(void) { return rate; }
__attribute__((export_name("audio_channels"))) int audio_channels(void) { return channels; }

// Keeps `length` samples from `start` (negative: leading silence); whatever the packets do
// not cover is silence, so every window is complete and joins the next one exactly.
__attribute__((export_name("audio_window"))) int audio_window(int start, int length) {
  window_start = start;
  window_length = length;
  cursor = 0;
  if (!channels) channels = 2, rate = 48000; // nothing decoded: a silent window
  avcodec_free_context(&encoder);
  const AVCodec *flac = avcodec_find_encoder(AV_CODEC_ID_FLAC);
  if (!flac || !(encoder = avcodec_alloc_context3(flac))) return -20;
  encoder->sample_rate = rate;
  encoder->sample_fmt = AV_SAMPLE_FMT_S16;
  encoder->compression_level = 2;
  encoder->strict_std_compliance = FF_COMPLIANCE_EXPERIMENTAL;
  // A tenth of a second: windows of whole seconds end on a frame boundary.
  encoder->frame_size = rate / 10;
  av_channel_layout_default(&encoder->ch_layout, channels);
  return avcodec_open2(encoder, flac, NULL) < 0 ? -21 : encoder->frame_size;
}

// STREAMINFO (34 bytes).
__attribute__((export_name("audio_header"))) uint8_t *audio_header(void) { return encoder->extradata; }
__attribute__((export_name("audio_data"))) uint8_t *audio_data(void) { return encoded->data; }
__attribute__((export_name("audio_duration"))) int audio_duration(void) { return encoded->duration; }

// Encodes the next FLAC frame: its size, or 0 once the window is complete.
__attribute__((export_name("audio_encode"))) int audio_encode(void) {
  av_packet_unref(encoded);
  const int count = FFMIN(encoder->frame_size, window_length - cursor);
  if (count <= 0) return 0;
  block->nb_samples = count;
  block->format = AV_SAMPLE_FMT_S16;
  block->sample_rate = rate;
  block->pts = cursor;
  if (av_channel_layout_copy(&block->ch_layout, &encoder->ch_layout) < 0 || av_frame_get_buffer(block, 0) < 0) return -22;
  int16_t *out = (int16_t *)block->data[0];
  for (int i = 0; i < count; i++) {
    const int at = window_start + cursor + i;
    const float *in = at >= 0 && at < samples ? pcm + (size_t)at * channels : NULL;
    for (int c = 0; c < channels; c++) *out++ = in ? av_clip_int16(lrintf(in[c] * 32767.f)) : 0;
  }
  const int sent = avcodec_send_frame(encoder, block);
  av_frame_unref(block);
  if (sent < 0 || avcodec_receive_packet(encoder, encoded) < 0) return -23;
  encoded->duration = count;
  cursor += count;
  return encoded->size;
}
