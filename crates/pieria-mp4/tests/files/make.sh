#!/bin/sh
# Makes the MP4 and QuickTime test files in this folder, with ffmpeg run as a black box. Each
# holds a second of generated picture or tone and, in two, made-up subtitle lines or chapter
# titles: nothing from a real library. Run it from this folder; the files are committed, so this
# is only needed to change them.
set -eu

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
subs="$work/subs.srt"
cat > "$subs" <<'EOF'
1
00:00:00,000 --> 00:00:00,500
First line

2
00:00:00,500 --> 00:00:01,000
Second line
EOF

chapters="$work/chapters.txt"
cat > "$chapters" <<'EOF'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=250
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=250
END=600
title=Café scene
[CHAPTER]
TIMEBASE=1/1000
START=600
END=1000
title=Credits
EOF

picture='testsrc2=size=64x48:rate=24:duration=1'
tone='sine=frequency=440:sample_rate=48000:duration=1'
# Uncompressed and lossless audio is large, so those files get a quarter of a second.
short_tone='sine=frequency=440:sample_rate=48000:duration=0.25'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264, AAC in French and a timed-text subtitle, with the movie atom after the media data.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" -i "$subs" \
  -map 0 -map 1 -map 2 \
  -c:v libx264 -preset ultrafast -crf 40 \
  -c:a aac -b:a 32k -ac 2 -metadata:s:a:0 language=fra \
  -c:s mov_text \
  h264-aac-text.mp4

# HEVC tagged hvc1 with E-AC-3 in 5.1, the movie atom first.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$short_tone" \
  -c:v libx265 -preset ultrafast -crf 40 -tag:v hvc1 -x265-params log-level=error:info=0 \
  -c:a eac3 -b:a 192k -ac 6 \
  -movflags +faststart \
  hevc-eac3.mp4

# AV1 and Opus, fragmented.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libsvtav1 -preset 12 -crf 60 -svtav1-params log-level=0 \
  -c:a libopus -b:a 24k \
  -movflags frag_keyframe+empty_moov \
  av1-opus-fragmented.mp4

# ALAC in an M4A.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short_tone" -c:a alac alac.m4a

# QuickTime with H.264 and 16-bit PCM.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$short_tone" \
  -c:v libx264 -preset ultrafast -crf 40 -c:a pcm_s16le \
  h264-pcm.mov

# AAC in an M4A with three chapters, one with an accented title.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -i "$chapters" -map 0 -map_chapters 1 \
  -c:a aac -b:a 24k chapters.m4a

# QuickTime with AAC, which ffmpeg writes with a version 1 sound description and its esds in
# a wave atom, and 24-bit PCM at 96 kHz, which it writes with a version 2 description.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" \
  -f lavfi -i 'sine=frequency=440:sample_rate=96000:duration=0.1' \
  -map 0 -map 1 -c:a:0 aac -b:a:0 32k -c:a:1 pcm_s24le \
  sound-descriptions.mov

# H.264 with B-frames and AAC, fragmented at each key frame: the first fragment's samples are
# in the movie atom's tables, and the track fragment headers give no base offset.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=2' \
  -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=2' \
  -c:v libx264 -preset ultrafast -crf 40 -g 24 -bf 2 -c:a aac -b:a 24k \
  -movflags frag_keyframe+omit_tfhd_offset \
  h264-aac-fragmented.mp4
