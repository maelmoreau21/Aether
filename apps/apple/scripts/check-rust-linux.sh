#!/bin/sh
# Builds the shared Rust core and its Swift bindings on Linux (Docker), for
# scripts/check-swift-linux.sh (run next, in the swift image).
# The iOS and tvOS static libraries are no longer compiled here: aws-lc (hybrid
# post-quantum TLS) needs the headers of the Apple SDKs, so they are only built
# by scripts/build-xcframework.sh on macOS (.github/workflows/apple.yml).
#
#   docker build -t aether-apple-check apps/apple/docker
#   docker run --rm -v "$PWD:/work" -w /work \
#     -v aether-cargo:/usr/local/cargo/registry -v aether-target-apple:/work/target \
#     aether-apple-check sh apps/apple/scripts/check-rust-linux.sh
set -eu

cargo build --locked -p aether-client-ffi --lib
cargo run --locked -p aether-client-ffi --bin uniffi-bindgen -- generate \
    --library target/debug/libaether_ffi.so --language swift --out-dir target/apple-linux
