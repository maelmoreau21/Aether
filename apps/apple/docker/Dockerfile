# Linux image that builds the Rust core and its Swift bindings; the Apple
# targets themselves need the Apple SDKs, see the macOS workflow.
FROM rust:slim-trixie
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config \
    && rm -rf /var/lib/apt/lists/*
