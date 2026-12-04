#!/bin/bash
# Puts newer PipeWire headers into third_party/pipewire, for building on Ubuntu 22.04: its own are too
# old for the Rust crate. Linking still uses the system's old library, so nothing newer can get in.
#
#   export PKG_CONFIG_PATH=$(scripts/fetch-pipewire-headers.sh)
set -euo pipefail

version=1.0.5-1ubuntu3.3
base=https://launchpad.net/ubuntu/+archive/primary/+files
dir=$(dirname "$(dirname "$(realpath "$0")")")/third_party/pipewire
sums="1a0267989f02a8729cdb4df36d9acf3a5ac1a525200d428baffe8961ccb0e0ba  libpipewire-0.3-dev_${version}_amd64.deb
93a60e7656fb35c97a78159fd0556842c62c2d8b9aff096009f9a20c64c1f272  libspa-0.2-dev_${version}_amd64.deb"

if [ "$(cat "$dir/VERSION" 2>/dev/null)" != "$version" ]; then
    rm -rf "$dir"
    mkdir -p "$dir/pkgconfig"
    cd "$dir"
    while read -r _ deb; do curl -fsSLO "$base/$deb"; done <<<"$sums"
    sha256sum -c - <<<"$sums" >&2
    for deb in *.deb; do dpkg -x "$deb" .; done
    rm ./*.deb
    system=$(pkg-config --variable=libdir libpipewire-0.3)
    for pc in libpipewire-0.3 libspa-0.2; do
        sed "s|^includedir=.*|includedir=$dir/usr/include|; s|^libdir=.*|libdir=$system|" \
            "usr/lib/x86_64-linux-gnu/pkgconfig/$pc.pc" >"pkgconfig/$pc.pc"
    done
    echo "$version" >VERSION
fi
echo "$dir/pkgconfig"
