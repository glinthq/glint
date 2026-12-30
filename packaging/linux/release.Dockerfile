# The system Glint's Linux release is built on (.github/workflows/release.yml): Ubuntu 22.04, whose
# C library (2.35) is the oldest the release runs on, with what the build links against. The Rust
# toolchain and the crates are not in it: the workflow lends the container its own.
FROM ubuntu:22.04
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      build-essential pkg-config ca-certificates \
      libxcb1-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev \
      libwayland-dev libfontconfig-dev libfreetype-dev libasound2-dev \
 && rm -rf /var/lib/apt/lists/*
