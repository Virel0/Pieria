#!/bin/sh
# Makes the remux test files in this folder, with ffmpeg run as a black box: four seconds of
# generated picture and tone, with a keyframe every two seconds and B-frames, so a copy has two
# segments and decode times that differ from presentation times. Run it from this folder; the
# files are committed, so this is only needed to change them.
set -eu

picture='testsrc2=size=64x48:rate=12:duration=4'
tone='sine=frequency=440:sample_rate=48000:duration=4'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264 at 12 fps with B-frames held back two frames and closed groups of pictures, with AAC, whose
# encoder delay Matroska keeps as the track's codec delay.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx264 -preset medium -crf 45 -bf 3 -g 24 \
  -c:a aac -b:a 16k -ac 1 \
  h264-bframes.mkv

# HEVC with B-frames and open groups of pictures (x265's default), with E-AC-3.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx265 -preset fast -crf 45 -x265-params log-level=error:bframes=3:keyint=24 \
  -c:a eac3 -b:a 32k -ac 1 \
  hevc-open-gop.mkv

# The same streams in MP4, which stores decode times and an edit list.
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-bframes.mkv -c copy h264-bframes.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-open-gop.mkv -c copy -tag:v hvc1 hevc-open-gop.mp4

# Dolby Vision, synthetic: a second of 10-bit HEVC, to which Pieria's RPU writer adds an RPU per
# frame (examples/dolby_vision_p7.rs): profile 7 with an enhancement layer NAL unit per frame,
# its residual able to be non-zero (fel) or always zero (mel), and profile 8.1. ffmpeg copies
# each into an ordinary MP4 file, and from that into Matroska; it keeps the Dolby Vision record
# only with -strict unofficial.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=12:duration=1' -pix_fmt yuv420p10le \
  -c:v libx265 -preset fast -crf 45 -x265-params log-level=error:bframes=2:keyint=6:info=0 \
  -tag:v hvc1 dv-base.mp4
for kind in fel mel p81; do
  cargo run -q -p pieria-remux --example dolby_vision_p7 -- dv-base.mp4 "dv-$kind.frag.mp4" "$kind"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "dv-$kind.frag.mp4" -c copy -tag:v hvc1 -strict unofficial "dv-$kind.mp4"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "dv-$kind.mp4" -c copy -strict unofficial "dv-$kind.mkv"
  rm "dv-$kind.frag.mp4"
done
rm dv-base.mp4 dv-mel.mkv dv-p81.mkv dv-fel.mp4
mv dv-fel.mkv dolby-vision-7-fel.mkv
mv dv-mel.mp4 dolby-vision-7-mel.mp4
mv dv-p81.mp4 dolby-vision-81.mp4
