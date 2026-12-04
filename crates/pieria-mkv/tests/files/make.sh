#!/bin/sh
# Makes the Matroska and WebM test files in this folder, with ffmpeg run as a black box. Each
# holds a second of generated picture and tone and two made-up subtitle lines: nothing from a
# real library. Run it from this folder; the files are committed, so this is only needed to
# change them. ffmpeg's version changes the bytes but not what the tests read.
set -eu

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
subs="$work/subs.srt"
chapters="$work/chapters.txt"
notes="$work/notes.txt"
cat > "$subs" <<'EOF'
1
00:00:00,000 --> 00:00:00,500
First line

2
00:00:00,500 --> 00:00:01,000
Second line
EOF
cat > "$chapters" <<'EOF'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=500
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=500
END=1000
title=Ending
EOF
printf 'A made-up attachment.\n' > "$notes"

picture='testsrc2=size=64x48:rate=24:duration=1'
tone='sine=frequency=440:sample_rate=48000:duration=1'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264, AAC and SubRip, with languages, names and flags set, two chapters and an attachment.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" -i "$subs" -i "$chapters" \
  -map 0 -map 1 -map 2 -map_chapters 3 \
  -attach "$notes" -metadata:s:t mimetype=text/plain \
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
