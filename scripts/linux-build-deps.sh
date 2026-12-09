#!/bin/sh
# Install the system packages med needs to build on Debian or Ubuntu.
# ci.yml and release.yml both run this, so the list lives in one place.
# Usage: scripts/linux-build-deps.sh [extra-package...]   (runs apt-get with sudo)
set -eu
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  pkg-config libfontconfig-dev libfreetype-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libx11-xcb-dev \
  libxcb1-dev libvulkan1 \
  "$@"
