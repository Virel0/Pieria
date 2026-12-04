#!/bin/sh
# Makes the MPEG transport stream test files in this folder, with ffmpeg run as a black box.
# Each holds two seconds of generated picture and tone: nothing from a real library. Run it
# from this folder; the files are committed, so this is only needed to change them.
set -eu

picture='testsrc2=size=64x48:rate=24:duration=2'
tone='sine=frequency=440:sample_rate=48000:duration=2'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264 with a key frame every second, and AAC in French.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx264 -preset ultrafast -crf 40 -g 24 \
  -c:a aac -b:a 32k -ac 2 -metadata:s:a:0 language=fra \
  h264-aac.ts

# HEVC and AC-3 with 192-byte packets, as Blu-ray's .m2ts has them.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx265 -preset ultrafast -crf 40 -g 24 -x265-params log-level=error \
  -c:a ac3 -b:a 96k \
  -f mpegts -mpegts_m2ts_mode 1 hevc-ac3.m2ts
