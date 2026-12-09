#!/bin/sh
# Makes the H.264 streams the GPU tests use, encoded by libx264 through ffmpeg as a black box
# from ffmpeg's testsrc2, as Annex B byte streams. Run it from this folder; the files are
# committed, so this is only needed to change them.
#
# high-176x144.h264, which the encoder's output checks are tested on: three pictures at 176x144,
# High profile, an IDR picture then P pictures (no B pictures).
#
# For the decoder: the same stream; a B-pyramid with four references, explicit weights for P
# pictures and implicit ones for B pictures; and interlaced frames (MBAFF) with B pictures. Each
# has NAME.crc beside it: the CRC-32 of each picture ffmpeg's decoder puts out, as NV12, in
# output order, which the decoder's GPU test compares its pictures with.
set -eu

ffmpeg -hide_banner -loglevel error -y -f lavfi -i testsrc2=size=176x144:rate=15 -frames:v 3 \
  -c:v libx264 -profile:v high -bf 0 -g 3 -x264-params ref=1 high-176x144.h264

source='testsrc2=size=176x144:rate=24'
quiet='-hide_banner -loglevel error -y -bitexact'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 12 -vf fade=in:0:12 -c:v libx264 -profile:v high \
  -bf 3 -x264-params b-pyramid=normal:ref=4:weightp=2:weightb=1 \
  -bsf:v filter_units=remove_types=6 pyramid-176x144.h264
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 8 -flags +ildct+ilme -c:v libx264 -profile:v high \
  -bf 2 -x264-params tff=1:ref=3 -bsf:v filter_units=remove_types=6 mbaff-176x144.h264

for name in high-176x144 pyramid-176x144 mbaff-176x144; do
  ffmpeg -hide_banner -loglevel error -i "$name.h264" -fps_mode passthrough -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
