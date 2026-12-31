#!/bin/sh
set -eu
base=/mnt/storage/disk1/my_cloud_gen2/tools/ffmpeg
lib="$base/usr/lib/x86_64-linux-gnu"
export LD_LIBRARY_PATH="$lib:$lib/pulseaudio:$lib/blas:$lib/lapack"
exec "$base/usr/bin/ffmpeg" "$@"
