#!/bin/sh
# Makes the H.264 stream the encoder's output checks are tested on: three pictures of ffmpeg's
# testsrc2 at 176x144, High profile, an IDR picture then P pictures (no B pictures), encoded by
# libx264 through ffmpeg as a black box, as an Annex B byte stream. Run it from this folder; the
# file is committed, so this is only needed to change it.
set -eu

ffmpeg -hide_banner -loglevel error -y -f lavfi -i testsrc2=size=176x144:rate=15 -frames:v 3 \
  -c:v libx264 -profile:v high -bf 0 -g 3 -x264-params ref=1 high-176x144.h264
