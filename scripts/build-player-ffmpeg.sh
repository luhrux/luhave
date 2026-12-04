#!/bin/bash
# Builds the small FFmpeg that plays clips in the Linux package, into third_party/player-ffmpeg.
#
# On Linux, WebKit plays video through GStreamer and its plugin for FFmpeg 4.4. Ubuntu's build of that is
# GPL, because it contains x264 and others. This one has the same interface, is LGPL, and only decodes
# what Luhave records.
set -euo pipefail

version=4.4.9
sha256=c85dc1f9f35c34bcd1bbba3fdbb44ece296e13769f822534b28b7b1c7be302a1
url=https://ffmpeg.org/releases/ffmpeg-$version.tar.xz

out=$(dirname "$(dirname "$(realpath "$0")")")/third_party/player-ffmpeg
if [ "$(cat "$out/VERSION" 2>/dev/null)" = "$version" ]; then exit 0; fi
work=${LUHAVE_PLAYER_WORK:-$HOME/.cache/luhave-player-ffmpeg}
rm -rf "$work"
mkdir -p "$work" "$out"
curl -fsSL -o "$out/ffmpeg-$version.tar.xz" "$url"
echo "$sha256  $out/ffmpeg-$version.tar.xz" | sha256sum -c -
tar -C "$work" -xJf "$out/ffmpeg-$version.tar.xz"
cd "$work/ffmpeg-$version"
./configure --prefix="$work/prefix" --enable-shared --disable-static --disable-debug --disable-doc \
    --disable-programs --disable-network --disable-autodetect --disable-everything --enable-libdav1d \
    --enable-decoder=h264,hevc,libdav1d,aac --enable-parser=h264,hevc,av1,aac \
    --enable-bsf=h264_mp4toannexb,hevc_mp4toannexb,extract_extradata --extra-version=luhave-player \
    >"$work/configure.log"
grep -q '^License: LGPL version 2.1 or later' "$work/configure.log"
make -j"$(nproc)" >/dev/null 2>"$work/make.log"
make install >/dev/null
rm -rf "$out/lib"
mkdir "$out/lib"
cp -P "$work"/prefix/lib/lib*.so.* "$out/lib/"
cp COPYING.LGPLv2.1 "$out/"
echo "$version" >"$out/VERSION"
