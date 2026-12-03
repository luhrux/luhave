#!/bin/sh
# Cargo runner for Linux: run a program with the FFmpeg libraries of third_party/ffmpeg/sdk.
lib=$(dirname "$(readlink -f "$0")")/../third_party/ffmpeg/sdk/lib
LD_LIBRARY_PATH="$lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" exec "$@"
