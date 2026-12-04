#!/bin/bash
# Builds Luhave's FFmpeg for Linux (x86-64) and puts it into third_party/ffmpeg/sdk.
#
#   usage (after setup-linux-dev.sh):  scripts/build-ffmpeg-linux.sh
#
# Uses the published source archive of the Windows build, so both have the same versions and licenses.
# Differences: VA-API (AMD and Intel) instead of Windows' own interfaces. There is no H.264 encoder for
# the processor: the free ones are GPL or need a patent license of their own. AV1 has one (SVT-AV1).
set -euo pipefail

version=n9.1-luhave1
sha256=1c168726d2a88dfb9cbeeaa2396f3de6827e87365d92f2e50c2424196387a4da
url=https://github.com/luhrux/luhave/releases/download/ffmpeg-$version/ffmpeg-$version-source.tar.xz

root=$(dirname "$(dirname "$(realpath "$0")")")
sdk=$root/third_party/ffmpeg/sdk
if [ "${1:-}" != --force ] && [ "$(cat "$sdk/VERSION" 2>/dev/null)" = "$version-linux" ]; then
    echo "FFmpeg $version is already in $sdk"
    exit 0
fi

work=${LUHAVE_FFMPEG_WORK:-$HOME/.cache/luhave-ffmpeg}
archive=$work/ffmpeg-$version-source.tar.xz
src=$work/ffmpeg-$version-source
prefix=$work/prefix
mkdir -p "$work"
[ -f "$archive" ] || curl -fsSL -o "$archive" "$url"
echo "$sha256  $archive" | sha256sum -c -
rm -rf "$src" "$prefix" "$work"/b-* "$work/sdk"
tar -C "$work" -xJf "$archive"
mkdir -p "$prefix"
export PKG_CONFIG_PATH=$prefix/lib/pkgconfig
cmake_args=(-GNinja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib
    -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON)

echo "== zlib"
(cd "$src/zlib" && CFLAGS="-O2 -fPIC" ./configure --static --prefix="$prefix" >/dev/null && make -j"$(nproc)" install >/dev/null)
echo "== nv-codec-headers"
make -C "$src/nv-codec-headers" PREFIX="$prefix" install >/dev/null
echo "== libvpl"
cmake -S "$src/libvpl" -B "$work/b-vpl" "${cmake_args[@]}" -DBUILD_EXAMPLES=OFF -DINSTALL_EXAMPLES=OFF \
    -DBUILD_TESTS=OFF >/dev/null
ninja -C "$work/b-vpl" install >/dev/null
# One line only: older versions of pkg-config refuse a second.
sed -i '/^Libs.private:/d' "$prefix/lib/pkgconfig/vpl.pc"
echo "Libs.private: -lstdc++ -ldl" >>"$prefix/lib/pkgconfig/vpl.pc"
echo "== svt-av1"
cmake -S "$src/svt-av1" -B "$work/b-svt" "${cmake_args[@]}" -DBUILD_TESTING=OFF -DBUILD_APPS=OFF \
    -DSVT_AV1_LTO=OFF >/dev/null
ninja -C "$work/b-svt" install >/dev/null
echo "== dav1d"
meson setup "$work/b-dav1d" "$src/dav1d" --prefix "$prefix" --libdir lib --buildtype release \
    --default-library static -Db_staticpic=true -Denable_tools=false -Denable_tests=false >/dev/null
ninja -C "$work/b-dav1d" install >/dev/null

echo "== ffmpeg"
mkdir "$work/b-ffmpeg"
cd "$work/b-ffmpeg"
"$src/ffmpeg/configure" --prefix="$work/sdk" --pkg-config-flags=--static --extra-version=luhave1 \
    --extra-cflags="-I$prefix/include" --extra-ldflags="-L$prefix/lib" --extra-ldexeflags="-Wl,-rpath,'\$\$ORIGIN/../lib'" \
    --extra-ldsoflags="-Wl,-rpath,'\$\$ORIGIN'" \
    --enable-shared --disable-static --disable-debug --disable-doc --disable-ffplay --disable-network \
    --disable-autodetect --enable-zlib --enable-libdrm --enable-vaapi \
    --enable-ffnvcodec --enable-nvenc --enable-libvpl --enable-libsvtav1 --enable-libdav1d
make -j"$(nproc)" >/dev/null
make install >/dev/null

mkdir -p "$work/sdk/licenses"
# AMF is AMD's interface on Windows; not in this build.
grep -v '^amf ' "$src/VERSIONS.txt" >"$work/sdk/licenses/VERSIONS.txt"
cp "$src/ffmpeg/COPYING.LGPLv2.1" "$work/sdk/licenses/FFmpeg.txt"
cat "$src/svt-av1/LICENSE.md" "$src/svt-av1/PATENTS.md" >"$work/sdk/licenses/SVT-AV1.txt"
cp "$src/dav1d/COPYING" "$work/sdk/licenses/dav1d.txt"
cp "$src/libvpl/LICENSE" "$work/sdk/licenses/libvpl.txt"
cp "$src/zlib/LICENSE" "$work/sdk/licenses/zlib.txt"
sed -n '1,/\*\//p' "$src/nv-codec-headers/include/ffnvcodec/nvEncodeAPI.h" >"$work/sdk/licenses/nv-codec-headers.txt"
rm -rf "$work/sdk/share" "$work/sdk/lib/pkgconfig"
echo "$version-linux" >"$work/sdk/VERSION"
mkdir -p "$(dirname "$sdk")"
rm -rf "$sdk"
mv "$work/sdk" "$sdk"
echo "FFmpeg $version is now in $sdk"
