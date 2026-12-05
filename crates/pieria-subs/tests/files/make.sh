#!/bin/sh
# Makes the Matroska and MP4 test files in this folder from its hand-written subtitle files,
# with ffmpeg run as a black box: eight seconds of a tiny generated picture, so the files start
# at zero as real videos do, the subtitle tracks, and in the Matroska file two stand-in font
# attachments (a line of text each, not real fonts) and a note. Run it from this folder; the files are committed, so this is only needed to change
# them. ffmpeg's version changes the bytes but not what the tests read.
set -eu

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf 'A stand-in for a TrueType font.\n' > "$work/Title Font.ttf"
printf 'A stand-in for an OpenType font.\n' > "$work/sign"
printf 'A made-up attachment.\n' > "$work/notes.txt"
quiet='-hide_banner -loglevel error -y -bitexact'
picture='testsrc2=size=32x24:rate=5:duration=8'
video='-c:v libx264 -preset ultrafast -crf 51'

# Video, then SubRip, ASS, SSA and WebVTT tracks, two fonts (one known by its type alone) and a note.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -i styled.srt -i script.ass -i old.ssa -i cues.vtt \
  -map 0 -map 1 -map 2 -map 3 -map 4 $video -c:s copy \
  -attach "$work/Title Font.ttf" -metadata:s:t:0 mimetype=application/x-truetype-font \
  -attach "$work/sign" -metadata:s:t:1 mimetype=font/otf \
  -attach "$work/notes.txt" -metadata:s:t:2 mimetype=text/plain \
  text-tracks.mkv

# Video and 3GPP timed text, from the SubRip file.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -i styled.srt $video -c:s mov_text timed-text.mp4
