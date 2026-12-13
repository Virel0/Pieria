#!/bin/sh
# Makes the streams the CPU decoder's tests decode, encoded by libx264 through ffmpeg as a black
# box from ffmpeg's testsrc2, as Annex B byte streams with SEI units dropped, each a few KB.
# Run it from this folder; the files are committed, so this is only needed to change them.
# NAME.crc holds the CRC-32 of each picture ffmpeg's decoder puts out, as NV12, in output order.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
h264() {
  name=$1
  size=$2
  frames=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=24" -frames:v "$frames" "$@" \
    -c:v libx264 -bsf:v filter_units=remove_types=6 -f h264 "$name.h264"
}

# Intra only, CAVLC, without the deblocking filter.
h264 cavlc-intra-nodb 128x96 3 -profile:v baseline -x264-params keyint=1:no-deblock=1

for name in cavlc-intra-nodb; do
  ffmpeg -hide_banner -loglevel error -i "$name.h264" -fps_mode passthrough -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
