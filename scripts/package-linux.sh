#!/bin/bash
# Builds dist/Luhave_<version>_x86_64.AppImage, one file that runs on most Linux distributions.
#
#   usage:  scripts/package-linux.sh            the package
#           scripts/package-linux.sh --sources  afterwards: the source code of the packed libraries,
#                                               which the licenses want next to the package
#
# Run it on Ubuntu 22.04, the oldest system it then works on (a container or debootstrap folder is
# enough), after setup-linux-dev.sh, build-ffmpeg-linux.sh and "npm --prefix ui install".
set -euo pipefail

cd "$(dirname "$(dirname "$(realpath "$0")")")"
root=$PWD
. /etc/os-release
if [ "$VERSION_ID" != 22.04 ]; then
    echo "This needs Ubuntu 22.04: libraries from here do not work on anything older." >&2
    exit 1
fi
need=(dconf-gsettings-backend gsettings-desktop-schemas gstreamer1.0-plugins-base gstreamer1.0-plugins-good
    gstreamer1.0-plugins-bad gstreamer1.0-gl gstreamer1.0-libav gstreamer1.0-pulseaudio libdav1d-dev squashfs-tools dpkg-dev)
if ! dpkg -s "${need[@]}" >/dev/null 2>&1; then
    echo "Install these first: ${need[*]}" >&2
    exit 1
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=$root/target/appimage
app=$out/AppDir
sys=/usr/lib/x86_64-linux-gnu
mkdir -p "$out" dist

runtime_version=20251108
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
runtime=$out/runtime-$runtime_version

if [ "${1:-}" = --sources ]; then
    stage=$out/sources/luhave-$version-linux-libraries-source
    rm -rf "$out/sources"
    mkdir -p "$stage"
    cp "$out/packages.txt" "$stage/PACKAGES.txt"
    cp packaging/linux/SOURCES.txt "$stage/README.txt"
    cp third_party/player-ffmpeg/ffmpeg-*.tar.xz scripts/build-player-ffmpeg.sh scripts/package-linux.sh "$stage/"
    curl -fsSL -o "$stage/appimage-runtime-$runtime_version.tar.gz" \
        "https://github.com/AppImage/type2-runtime/archive/refs/tags/$runtime_version.tar.gz"
    cd "$stage"
    # Built into the runtime, in the versions its scripts/common/install-dependencies.sh names.
    curl -fsSLO https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz
    curl -fsSL -o squashfuse-0.5.2.tar.gz https://github.com/vasi/squashfuse/archive/0.5.2.tar.gz
    sha256sum -c - <<'EOS'
70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0  fuse-3.15.0.tar.xz
db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3  squashfuse-0.5.2.tar.gz
EOS
    awk 'NR > 1 { print $2 "=" $3 }' PACKAGES.txt | sort -u | xargs apt-get source --download-only -qq
    sha256sum -- * >SHA256SUMS
    cd "$out/sources"
    # The parts are compressed already.
    tar -cf "$root/dist/luhave-$version-linux-libraries-source.tar" "$(basename "$stage")"
    ls -la "$root/dist"
    exit 0
fi

if [ -z "${LUHAVE_UPDATE_KEY:-}" ] && grep -q '^LUHAVE_UPDATE_KEY = ""' .cargo/config.toml; then
    echo "There is no key for updates yet: node scripts/make-update-key.mjs (see DEVELOPMENT.md)" >&2
    exit 1
fi

echo "== App"
PKG_CONFIG_PATH=$(bash scripts/fetch-pipewire-headers.sh)
export PKG_CONFIG_PATH
bash scripts/build-player-ffmpeg.sh
LD_LIBRARY_PATH=$root/third_party/ffmpeg/sdk/lib node scripts/third-party-notices.mjs
./ui/node_modules/.bin/tauri build --no-bundle

echo "== Files"
rm -rf "$app"
mkdir -p "$app"/usr/{bin,lib/gstreamer-1.0,lib/gio/modules,wrap,share/glib-2.0/schemas,share/doc/luhave} "$app/usr/fallback"
cp target/release/luhave "$app/usr/bin/"
install -m755 packaging/linux/AppRun "$app/AppRun"
install -m755 packaging/linux/xdg-open "$app/usr/wrap/xdg-open"
cp packaging/linux/luhave.desktop "$app/luhave.desktop"
cp app/icons/128x128@2x.png "$app/luhave.png"
ln -s luhave.png "$app/.DirIcon"
cp -P third_party/ffmpeg/sdk/lib/lib{avcodec,avformat,avutil,swresample,swscale}.so.* "$app/usr/lib/"
cp -P third_party/player-ffmpeg/lib/lib{avcodec,avfilter,avformat,avutil,swresample,swscale}.so.* "$app/usr/lib/"
cp -r $sys/webkit2gtk-4.1 "$app/usr/lib/"
rm "$app/usr/lib/webkit2gtk-4.1/MiniBrowser"
for p in app audioconvert audiofx audioparsers audiorate audioresample autodetect coreelements gio interleave isomp4 \
    libav opengl playback pulseaudio typefindfunctions videoconvert videoparsersbad videoscale volume; do
    cp "$sys/gstreamer-1.0/libgst$p.so" "$app/usr/lib/gstreamer-1.0/"
done
cp $sys/gio/modules/libdconfsettings.so "$app/usr/lib/gio/modules/"
cp $sys/gdk-pixbuf-2.0/2.10.0/loaders/libpixbufloader-{svg,ico}.so "$app/usr/lib/"
# Without folders: the loaders are found through the rpath of the library that opens them.
$sys/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders $sys/gdk-pixbuf-2.0/2.10.0/loaders/libpixbufloader-{svg,ico}.so |
    sed "s|$sys/gdk-pixbuf-2.0/2.10.0/loaders/||" >"$app/usr/lib/gdk-pixbuf-loaders.cache"
cp /usr/share/glib-2.0/schemas/org.g* "$app/usr/share/glib-2.0/schemas/"
glib-compile-schemas "$app/usr/share/glib-2.0/schemas"

echo "== Libraries"
# The C library and the graphics driver with its helpers always come from the system.
never='^(ld-linux.*|lib(c|m|dl|rt|pthread|resolv|util|anl|nsl|mvec|GL|GLX|GLdispatch|OpenGL|EGL|GLESv2|gbm|drm|drm_.*)\.so.*)$'
# These too if it has them, because the driver and the desktop use them as well.
prefer='^lib(stdc\+\+|gcc_s|X11.*|Xau|Xdmcp|Xext|Xfixes|Xrender|Xi|Xrandr|Xcursor|Xcomposite|Xdamage|Xinerama|xcb.*|xshmfence|wayland-.*|xkbcommon|z|expat|fontconfig|freetype|harfbuzz|fribidi|thai|datrie|graphite2|asound|pipewire-.*|va.*|uuid|udev|systemd|p11-kit|gpg-error|ICE|SM)\.so'
export LD_LIBRARY_PATH=$app/usr/lib
: >"$out/used.txt"
while read -r name path; do
    if [[ $name =~ $never ]] || [[ $path = "$app"/* ]]; then continue; fi
    if [[ $name =~ $prefer ]]; then
        mkdir -p "$app/usr/fallback/$name"
        cp -L "$path" "$app/usr/fallback/$name/$name"
    else
        cp -L "$path" "$app/usr/lib/$name"
    fi
    realpath "$path" >>"$out/used.txt"
done < <(find "$app/usr" -type f \( -name '*.so*' -o -path '*/bin/*' -o -name 'WebKit*Process' \) -exec ldd {} + |
    awk '$2 == "=>" { if ($3 == "not") { print "missing " $1 > "/dev/stderr"; exit 1 } print $1, $3 }' | sort -u)
unset LD_LIBRARY_PATH
find $sys/gstreamer-1.0 $sys/webkit2gtk-4.1 $sys/gio/modules $sys/gdk-pixbuf-2.0 -name '*.so' | while read -r f; do
    if [ -n "$(find "$app/usr" -name "$(basename "$f")")" ]; then realpath "$f"; fi
done >>"$out/used.txt"
chmod -R u+w "$app"

# Everything finds its libraries next to itself, without variables that other programs would inherit.
find "$app/usr/lib" "$app/usr/fallback" -type f -name '*.so*' -print0 | while IFS= read -r -d '' f; do
    up=$(realpath --relative-to="$(dirname "$f")" "$app/usr/lib")
    patchelf --set-rpath "\$ORIGIN/$up" "$f"
done
patchelf --set-rpath "\$ORIGIN/.." "$app"/usr/lib/webkit2gtk-4.1/WebKit*Process
patchelf --set-rpath "\$ORIGIN/../lib" "$app/usr/bin/luhave"

# WebKit has the folder of its own programs built in. AppRun starts Luhave in AppDir/usr, so make it
# relative to that: "./////…lib/webkit2gtk-4.1", at the same length.
old=$sys/webkit2gtk-4.1
tail=lib/webkit2gtk-4.1
new=.$(printf "%$((${#old} - ${#tail} - 1))s" | tr ' ' /)$tail
webkit=$app/usr/lib/libwebkit2gtk-4.1.so.0
size=$(stat -c %s "$webkit")
sed -i "s|${old//./\.}|$new|g" "$webkit"
if ! grep -q "$new" "$webkit" || grep -q "$old" "$webkit" || [ "$(stat -c %s "$webkit")" != "$size" ]; then
    echo "WebKit's folder was not replaced" >&2
    exit 1
fi

echo "== Licenses"
echo "package source version" >"$out/packages.txt"
sort -u "$out/used.txt" | while read -r f; do
    # Packages from before the folders were merged are listed without /usr.
    dpkg -S "$f" 2>/dev/null || dpkg -S "${f#/usr}"
done | cut -d: -f1 | sort -u | while read -r p; do
    dpkg-query -W -f '${Package} ${source:Package} ${source:Version}\n' "$p:amd64" 2>/dev/null ||
        dpkg-query -W -f '${Package} ${source:Package} ${source:Version}\n' "$p"
done >>"$out/packages.txt"
doc=$app/usr/share/doc/luhave
mkdir "$doc/libraries"
awk 'NR > 1 { print $1 }' "$out/packages.txt" | while read -r p; do
    cp -L "/usr/share/doc/$p/copyright" "$doc/libraries/$p.txt"
done
cp -L /usr/share/common-licenses/{LGPL-2,LGPL-2.1,LGPL-3,GPL-2,GPL-3,Apache-2.0,MPL-2.0} "$doc/libraries/"
cp "$out/packages.txt" "$doc/libraries/PACKAGES.txt"
cp packaging/linux/SOURCES.txt "$doc/libraries/README.txt"
cp LICENSE-MIT LICENSE-APACHE packaging/THIRD_PARTY_NOTICES.txt "$doc/"
cp third_party/ffmpeg/sdk/licenses/FFmpeg.txt "$doc/FFmpeg-LGPL-2.1.txt"

echo "== AppImage"
[ -f "$runtime" ] || curl -fsSL -o "$runtime" \
    "https://github.com/AppImage/type2-runtime/releases/download/$runtime_version/runtime-x86_64"
echo "$runtime_sha256  $runtime" | sha256sum -c -
image=$root/dist/Luhave_${version}_x86_64.AppImage
rm -f "$out/app.squashfs" "$image"
mksquashfs "$app" "$out/app.squashfs" -root-owned -noappend -comp zstd -Xcompression-level 19 -b 256K -quiet -no-progress
cat "$runtime" "$out/app.squashfs" >"$image"
chmod +x "$image"
ls -la "$image"
sha256sum "$image"
