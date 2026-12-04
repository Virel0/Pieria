#!/bin/sh
# Makes the raw H.264 and HEVC streams in this folder, one generated frame each, with ffmpeg
# run as a black box: nothing from a real library. Their parameter sets are what the tests
# read. Run it from this folder; the files are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
frame() { printf 'testsrc2=size=%s:rate=24:duration=0.042' "$1"; }

# 1080p High, coded as 1088 lines and cropped.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 1920x1080)" -frames:v 1 \
  -c:v libx264 -preset ultrafast -crf 51 -profile:v high h264-1080p.h264

# 10-bit HDR10: BT.2020 primaries and matrix, PQ transfer, limited range.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libx264 -preset ultrafast -crf 51 -pix_fmt yuv420p10le h264-hdr10.h264

# 4:2:2, full range.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -vf setparams=range=pc -c:v libx264 -preset ultrafast -crf 51 -pix_fmt yuv422p h264-422.h264

# Interlaced 720x480 with a 40:33 sample aspect ratio and 30000/1001 timing.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=720x480:rate=30000/1001:duration=0.034" -frames:v 1 \
  -vf setsar=40/33 -flags +ildct+ilme -c:v libx264 -preset ultrafast -crf 51 \
  -x264-params tff=1 h264-interlaced.h264

# HEVC 1080p Main, cropped by its conformance window.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 1920x1080)" -frames:v 1 \
  -c:v libx265 -preset ultrafast -crf 51 -x265-params log-level=error hevc-1080p.h265

# HEVC Main 10 marked as HDR10.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libx265 -preset ultrafast -crf 51 -pix_fmt yuv420p10le -x265-params log-level=error \
  hevc-hdr10.h265

# HEVC 4:2:2 at 10 bits, a range extensions profile, with a 4:3 sample aspect ratio.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 -vf setsar=4/3 \
  -c:v libx265 -preset ultrafast -crf 51 -pix_fmt yuv422p10le -x265-params log-level=error \
  hevc-422.h265

# HEVC with three temporal sub-layers.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -c:v libx265 -preset medium -crf 51 -x265-params log-level=error:temporal-layers=3 \
  hevc-sublayers.h265
