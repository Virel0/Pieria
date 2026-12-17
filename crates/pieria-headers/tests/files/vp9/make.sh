#!/bin/sh
# Makes the VP9 streams in this folder with ffmpeg's libvpx-vp9 encoder run as a black box, a
# few frames of a generated picture each, in IVF, and records what ffmpeg's trace_headers filter
# prints for each frame's uncompressed header and each superframe index (NAME.trace: bit
# position, field, value), which the tests compare with Pieria's reading, and how many frames
# ffmpeg's decoder puts out, with their sizes (NAME.frames). Run it from this folder; the files
# are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'
pattern() { printf 'testsrc2=size=%s:rate=24' "$1"; }

# NAME SIZE FRAMES PIXEL-FORMAT OPTIONS...: one pass.
one() {
  name=$1 size=$2 frames=$3 format=$4
  shift 4
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(pattern "$size")" -frames:v "$frames" -pix_fmt "$format" \
    -c:v libvpx-vp9 "$@" "$name.ivf"
}

# As one, in two passes, which lets libvpx code hidden alternate reference frames.
two() {
  name=$1 size=$2 frames=$3 format=$4
  shift 4
  for pass in 1 2; do
    out=/dev/null
    [ "$pass" = 2 ] && out="$name.ivf"
    # shellcheck disable=SC2086
    ffmpeg $quiet -f lavfi -i "$(pattern "$size")" -frames:v "$frames" -pix_fmt "$format" \
      -c:v libvpx-vp9 -deadline good -cpu-used 4 -auto-alt-ref 1 -lag-in-frames 8 "$@" \
      -pass "$pass" -passlogfile "$name" -f ivf "$out"
  done
  rm -f "$name"-*.log
}

fast='-deadline realtime -cpu-used 8'
# Superframes holding a hidden alternate reference frame, and compound prediction.
two altref 128x96 24 yuv420p -b:v 100k -lag-in-frames 16
# Profile 2, 10 bits, with hidden frames.
two ten-bit 128x96 20 yuv420p10le -b:v 100k -lag-in-frames 16
# Segmentation with quantizer features, a new map each frame or kept.
two segments 96x64 10 yuv420p -b:v 60k -aq-mode 1
# Error resilient: every frame decoded without earlier probabilities.
two resilient 96x64 8 yuv420p -b:v 60k -error-resilient 1
# Two tile columns; then four tile rows, which libvpx codes only with one column.
# shellcheck disable=SC2086
one tiles 512x64 2 yuv420p $fast -b:v 100k -tile-columns 1
# shellcheck disable=SC2086
one tile-rows 64x256 2 yuv420p -deadline good -cpu-used 4 -b:v 100k -tile-columns 0 -tile-rows 2
# An odd size, cut from an even one.
# shellcheck disable=SC2086
one odd 34x18 4 yuv420p $fast -b:v 30k -vf crop=33:17:0:0:exact=1
# Lossless: the base quantizer index and its deltas 0.
# shellcheck disable=SC2086
one lossless 32x32 3 yuv420p $fast -lossless 1
# Formats the GPU path refuses: 4:4:4 (profile 1) and 12 bits (profile 2).
# shellcheck disable=SC2086
one four-four-four 32x32 2 yuv444p $fast -b:v 30k
# shellcheck disable=SC2086
one twelve-bit 32x32 2 yuv420p12le $fast -b:v 30k

for f in *.ivf; do
  name=${f%.ivf}
  ffmpeg -hide_banner -loglevel trace -i "$f" -c copy -bsf:v trace_headers -f null - 2>&1 |
    sed -n 's/^\[trace_headers @ [0-9a-fx]*\] //p' |
    awk '/^(Frame|Superframe Index)$/ || /^Frame: / { print; next }
         $1 ~ /^[0-9]+$/ && $(NF - 1) == "=" { print $1, $2, $NF }' > "$name.trace"
  ffprobe -v fatal -select_streams v -show_entries frame=width,height -of csv=p=0 "$f" \
    > "$name.frames"
done
