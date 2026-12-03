#!/bin/bash
# Installs what is needed to build Luhave on Ubuntu 24.04 (also in WSL). Run as your normal user;
# it asks for the sudo password. Rust and Node.js go into your home folder.
set -euo pipefail

node=v24.11.0

sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
    build-essential clang libclang-dev cmake ninja-build meson nasm pkg-config git curl ca-certificates \
    rsync xz-utils zip file patchelf \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev \
    libpipewire-0.3-dev libva-dev libdrm-dev libgbm-dev \
    mesa-va-drivers vainfo \
    gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav

if ! command -v "$HOME/.cargo/bin/cargo" >/dev/null; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal -c clippy,rustfmt
fi

if [ ! -x "$HOME/.local/node/bin/node" ]; then
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    name=node-$node-linux-x64.tar.xz
    curl -fsSL -o "$tmp/$name" "https://nodejs.org/dist/$node/$name"
    curl -fsSL "https://nodejs.org/dist/$node/SHASUMS256.txt" | grep " $name\$" | (cd "$tmp" && sha256sum -c -)
    mkdir -p "$HOME/.local/node"
    tar -xJf "$tmp/$name" -C "$HOME/.local/node" --strip-components 1
fi

echo 'Done. Add these to your PATH: ~/.cargo/bin and ~/.local/node/bin'
