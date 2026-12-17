#!/bin/sh
# Rebuilds apps/web/src/lib/player/audio-decoder/decoder.wasm (cinema audio decoded in the
# browser). The result is committed: no web build needs Emscripten. Run it from the repository:
#   docker run --rm -v "$PWD:/src" emscripten/emsdk:4.0.15 sh /src/scripts/build-audio-decoder.sh
# FFmpeg parts used here are LGPL 2.1 or later (no --enable-gpl).
set -eu
# Same pinned release as scripts/build-ffmpeg.sh.
version=9.1
sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
root=$(cd "$(dirname "$0")/.." && pwd)
directory=$root/apps/web/src/lib/player/audio-decoder
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT HUP INT TERM
curl --fail --location --proto '=https' --proto-redir '=https' --retry 3 \
  "https://ffmpeg.org/releases/ffmpeg-${version}.tar.xz" -o "$work/source.tar.xz"
printf '%s  %s\n' "$sha256" "$work/source.tar.xz" | sha256sum --check --status
tar -xJf "$work/source.tar.xz" -C "$work"
cd "$work/ffmpeg-$version"
flags='-O3 -flto -msimd128'
emconfigure ./configure --cc=emcc --cxx=em++ --ar=emar --ranlib=emranlib --nm=emnm \
  --target-os=none --arch=x86_32 --enable-cross-compile --disable-x86asm --disable-inline-asm \
  --disable-asm --disable-stripping --disable-runtime-cpudetect --disable-autodetect \
  --disable-pthreads --disable-everything --disable-programs --disable-doc --disable-debug \
  --disable-network --disable-avdevice --disable-avformat --disable-avfilter --disable-swscale \
  --disable-swresample --enable-decoder=ac3,eac3,dca,truehd --enable-encoder=flac \
  --extra-cflags="$flags"
emmake make -j "$(nproc)" libavcodec/libavcodec.a libavutil/libavutil.a
# shellcheck disable=SC2086
emcc $flags -I. "$directory/decoder.c" libavcodec/libavcodec.a libavutil/libavutil.a \
  -sSTANDALONE_WASM --no-entry -sALLOW_MEMORY_GROWTH -sMAXIMUM_MEMORY=256MB -sSTACK_SIZE=1MB \
  -o "$directory/decoder.wasm"
ls -l "$directory/decoder.wasm"
