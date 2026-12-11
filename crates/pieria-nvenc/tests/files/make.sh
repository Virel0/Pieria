#!/bin/sh
# Makes the AV1 streams of odd sizes the NVDEC GPU test decodes, encoded by SVT-AV1 through
# ffmpeg as a black box from ffmpeg's testsrc (testsrc2 rounds its size down to even), as OBUs in
# the low overhead format: six frames, a key frame then inter frames, at 255x143 and 1279x719.
# Each has NAME.crc beside it: the CRC-32 of each frame ffmpeg's libdav1d decoder puts out, as
# NV12 with its chroma rounded up, in output order. Run it from this folder; the files are
# committed, so this is only needed to change them.
set -eu

for size in 255x143 1279x719; do
  name="av1-odd-$size"
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc=size=$size:rate=24" -frames:v 6 \
    -pix_fmt yuv420p -c:v libsvtav1 -preset 8 -svtav1-params crf=50:keyint=6 -f obu "$name.obu" 2>&1 |
    grep -v '^Svt' || true
  ffmpeg -hide_banner -loglevel error -c:v libdav1d -i "$name.obu" -fps_mode passthrough \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
