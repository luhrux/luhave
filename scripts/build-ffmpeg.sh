#!/bin/bash
# Builds the FFmpeg that Luhave ships (Windows x64, cross-compiled with MinGW-w64).
#
#   usage (as root on Ubuntu 24.04, see DEVELOPMENT.md):  build-ffmpeg.sh <output folder>
#
# Results in the output folder:
#   ffmpeg-<version>-win64.zip          bin/ include/ lib/ licenses/ (what fetch-ffmpeg.ps1 uses)
#   ffmpeg-<version>-source.tar.xz      the exact sources and this script
#
# Contents: everything that is part of FFmpeg itself, the hardware encoder interfaces, and three
# small permissively licensed libraries. No GPL or nonfree parts, and no H.264/HEVC encoder that
# would need its own patent license: software H.264 comes from Windows (Media Foundation).
set -euo pipefail
out=$(realpath "$1")
self=$(realpath "$0")

# name | repository | commit
sources='
ffmpeg|https://github.com/FFmpeg/FFmpeg.git|b19b76de55
nv-codec-headers|https://github.com/FFmpeg/nv-codec-headers.git|f2053071ea93137255b6dcf42e9b4c9e0965a44e
amf|https://github.com/GPUOpen-LibrariesAndSDKs/AMF.git|57ee0cfb0e1a08d9041f77435653794c1b012be0
libvpl|https://github.com/intel/libvpl.git|412c5cffe3022d5ebb8a955c3b30afe7bd2e3929
svt-av1|https://github.com/AOMediaCodec/SVT-AV1.git|5fdf6b2f373bd96256bb6b45f892077b1b4431d9
dav1d|https://code.videolan.org/videolan/dav1d.git|6c7bee685677fd997a431302be4fea8ea4017606
zlib|https://github.com/madler/zlib.git|99623ef7097352da7993ba614161fd6a311e046e
'
version=n9.1-luhave1

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq git ca-certificates make cmake ninja-build meson nasm pkg-config xz-utils zip \
    gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix mingw-w64-x86-64-dev >/dev/null

work=/root/luhave-ffmpeg
prefix=$work/prefix
src=$work/ffmpeg-$version-source
rm -rf "$work"
mkdir -p "$src" "$prefix/lib/pkgconfig" "$prefix/include"

for s in $sources; do
    IFS='|' read -r name repo commit <<<"$s"
    echo "== source: $name"
    git init -q "$src/$name"
    # Short hashes cannot be fetched directly, so FFmpeg's release branch is fetched instead.
    if [ ${#commit} -eq 40 ]; then
        git -C "$src/$name" fetch -q --depth 1 "$repo" "$commit"
        git -C "$src/$name" checkout -q FETCH_HEAD
    else
        git -C "$src/$name" fetch -q --shallow-since=2026-09-01 "$repo" release/9.1
        git -C "$src/$name" checkout -q "$commit"
    fi
    printf '%s %s %s\n' "$name" "$repo" "$(git -C "$src/$name" rev-parse HEAD)" >>"$src/VERSIONS.txt"
    rm -rf "$src/$name/.git"
done
# Not needed for the headers Luhave uses, and under other licenses.
find "$src/amf" -mindepth 1 -maxdepth 1 ! -name amf ! -iname 'license*' -exec rm -rf {} +
find "$src/amf/amf" -mindepth 1 -maxdepth 1 ! -name public -exec rm -rf {} +
find "$src/amf/amf/public" -mindepth 1 -maxdepth 1 ! -name include -exec rm -rf {} +
cp "$self" "$src/build-ffmpeg.sh"
tar -C "$work" -cJf "$work/ffmpeg-$version-source.tar.xz" "$(basename "$src")"

host=x86_64-w64-mingw32
export PKG_CONFIG_LIBDIR=$prefix/lib/pkgconfig
export CFLAGS="-O2 -static-libgcc" CXXFLAGS="-O2"
cat >"$work/toolchain.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR AMD64)
set(CMAKE_C_COMPILER $host-gcc-posix)
set(CMAKE_CXX_COMPILER $host-g++-posix)
set(CMAKE_RC_COMPILER $host-windres)
set(CMAKE_FIND_ROOT_PATH $prefix /usr/$host)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
EOF
cmake_args=(-GNinja -DCMAKE_TOOLCHAIN_FILE="$work/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release
    -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF)

echo "== zlib"
make -C "$src/zlib" -f win32/Makefile.gcc PREFIX=$host- -j"$(nproc)" libz.a >/dev/null
cp "$src/zlib/libz.a" "$prefix/lib/"
cp "$src/zlib/zlib.h" "$src/zlib/zconf.h" "$prefix/include/"

echo "== nv-codec-headers, amf"
make -C "$src/nv-codec-headers" PREFIX="$prefix" install >/dev/null
cp -r "$src/amf/amf/public/include" "$prefix/include/AMF"

echo "== libvpl"
sed -i 's/^#if _MSC_VER < 1400$/#if defined(_MSC_VER) \&\& _MSC_VER < 1400/' \
    "$src/libvpl/libvpl/src/windows/mfx_dispatcher_defs.h"
cmake -S "$src/libvpl" -B "$work/b-vpl" "${cmake_args[@]}" -DBUILD_EXAMPLES=OFF -DINSTALL_EXAMPLES=OFF \
    -DBUILD_TESTS=OFF >/dev/null
ninja -C "$work/b-vpl" install >/dev/null
echo "Libs.private: -lstdc++" >>"$prefix/lib/pkgconfig/vpl.pc"

echo "== svt-av1"
cmake -S "$src/svt-av1" -B "$work/b-svt" "${cmake_args[@]}" -DBUILD_TESTING=OFF -DBUILD_APPS=OFF \
    -DSVT_AV1_LTO=OFF >/dev/null
ninja -C "$work/b-svt" install >/dev/null

echo "== dav1d"
cat >"$work/cross.txt" <<EOF
[binaries]
c = '$host-gcc-posix'
ar = '$host-ar'
strip = '$host-strip'
windres = '$host-windres'
pkg-config = 'pkg-config'
[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
EOF
meson setup "$work/b-dav1d" "$src/dav1d" --cross-file "$work/cross.txt" --prefix "$prefix" --libdir lib \
    --buildtype release --default-library static -Denable_tools=false -Denable_tests=false >/dev/null
ninja -C "$work/b-dav1d" install >/dev/null

echo "== ffmpeg"
mkdir "$work/b-ffmpeg"
cd "$work/b-ffmpeg"
unset CFLAGS CXXFLAGS
"$src/ffmpeg/configure" --prefix="$work/sdk" --target-os=mingw32 --arch=x86_64 --enable-cross-compile \
    --cross-prefix=$host- --cc=$host-gcc-posix --cxx=$host-g++-posix --pkg-config=pkg-config \
    --pkg-config-flags=--static --extra-version=luhave1 \
    --extra-cflags="-I$prefix/include" --extra-ldflags="-L$prefix/lib -static" \
    --enable-shared --disable-static --disable-debug --disable-doc --disable-ffplay --disable-network \
    --disable-autodetect --enable-w32threads \
    --enable-zlib --enable-d3d11va --enable-dxva2 --enable-mediafoundation \
    --enable-ffnvcodec --enable-nvenc --enable-amf --enable-libvpl --enable-libsvtav1 --enable-libdav1d
make -j"$(nproc)" >/dev/null
make install >/dev/null

echo "== package"
sdk=$work/sdk
mkdir -p "$sdk/licenses"
cp "$src/VERSIONS.txt" "$sdk/licenses/"
lic() { # <target name> <files…>
    local to=$1
    shift
    for f in "$@"; do
        [ -s "$f" ] || { echo "missing license: $f" >&2; exit 1; }
        cat "$f"
        echo
    done >"$sdk/licenses/$to.txt"
}
lic FFmpeg "$src/ffmpeg/COPYING.LGPLv2.1"
lic SVT-AV1 "$src"/svt-av1/LICENSE.md "$src"/svt-av1/PATENTS.md
lic dav1d "$src/dav1d/COPYING"
lic libvpl "$src/libvpl/LICENSE"
lic zlib "$src/zlib/LICENSE"
lic AMF "$src"/amf/LICENSE*
# This one has no license file; the text is the comment at the top of its headers.
sed -n '1,/\*\//p' "$src/nv-codec-headers/include/ffnvcodec/nvEncodeAPI.h" >"$work/nv.txt"
lic nv-codec-headers "$work/nv.txt"
# Compiler runtime, linked into the DLLs.
lic MinGW-w64-runtime /usr/share/doc/mingw-w64-x86-64-dev/copyright
lic GCC-runtime /usr/share/doc/gcc-mingw-w64-x86-64-posix-runtime/copyright
echo "$version" >"$sdk/VERSION"
rm -rf "$sdk/share" "$sdk/lib/pkgconfig"
(cd "$sdk" && zip -qr "$work/ffmpeg-$version-win64.zip" .)
mkdir -p "$out"
cp "$work/ffmpeg-$version-win64.zip" "$work/ffmpeg-$version-source.tar.xz" "$out/"
cd "$out" && sha256sum ffmpeg-$version-*
