#!/bin/sh
# Makes the Matroska and WebM test files in this folder, with ffmpeg run as a black box. Each
# holds a second of generated picture and tone and two made-up subtitle lines: nothing from a
# real library. Run it from this folder; the files are committed, so this is only needed to
# change them. ffmpeg's version changes the bytes but not what the tests read.
set -eu

subs=$(mktemp)
trap 'rm -f "$subs"' EXIT
cat > "$subs" <<'EOF'
1
00:00:00,000 --> 00:00:00,500
First line

2
00:00:00,500 --> 00:00:01,000
Second line
EOF

picture='testsrc2=size=64x48:rate=24:duration=1'
tone='sine=frequency=440:sample_rate=48000:duration=1'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264, AAC and SubRip, with languages, names and flags set.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" -i "$subs" \
  -map 0 -map 1 -map 2 \
  -c:v libx264 -preset ultrafast -crf 40 \
  -c:a aac -b:a 32k -ac 2 \
  -c:s srt \
  -metadata:s:a:0 language=fra -metadata:s:a:0 title=Stereo \
  -metadata:s:s:0 language=jpn -disposition:s:0 forced \
  h264-aac-srt.mkv

# AV1 and Opus in WebM.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libsvtav1 -preset 12 -crf 60 -svtav1-params log-level=0 \
  -c:a libopus -b:a 24k \
  av1-opus.webm

# 10-bit HEVC marked as HDR10: BT.2020 primaries and matrix, PQ transfer, limited range.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libx265 -preset ultrafast -crf 40 -pix_fmt yuv420p10le -x265-params log-level=error \
  hevc-hdr10.mkv
