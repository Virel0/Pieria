#!/bin/sh
# Makes the H.264 streams in this folder with ffmpeg's libx264 encoder run as a black box, a few
# frames of a generated picture each, and records what ffmpeg's trace_headers filter prints for
# their parameter sets and slice headers (NAME.trace: bit position, field, bits, value), which the
# tests compare with Pieria's reading. SEI units are dropped, as nothing reads them here. Run it
# from this folder; the files are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
pattern() { printf 'testsrc2=size=%s:rate=24' "$1"; }

encode() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet "$@" -bsf:v filter_units=remove_types=6 "$name.h264"
  # The fields of every unit after the first packet starts (the extradata repeats them), as
  # "position name bits value".
  ffmpeg -hide_banner -loglevel trace -i "$name.h264" -c copy -bsf:v trace_headers -f null - 2>&1 |
    sed -n 's/^\[trace_headers @ [0-9a-fx]*\] //p' |
    awk '/^Packet:/ { on = 1; next }
         on && /^(Sequence|Picture) Parameter Set$|^Slice Header$/ { print; next }
         on && $1 ~ /^[0-9]+$/ { print $1, $2, $(NF - 2), $NF }' > "$name.trace"
}

# Baseline: CAVLC, picture order count type 2, two slices a picture, constrained intra
# prediction, and 60x44 cropped from 64x48.
encode baseline -f lavfi -i "$(pattern 60x44)" -frames:v 3 -c:v libx264 -preset medium \
  -profile:v baseline -x264-params slices=2:constrained-intra=1:ref=2

# Main: CABAC, B-frames as references (pyramid), explicit weights for P slices on a fade in,
# with the duplicated references x264 orders them by, and NAL HRD parameters.
encode main -f lavfi -i "$(pattern 64x48)" -frames:v 6 -vf fade=in:0:6 -c:v libx264 \
  -preset medium -profile:v main -bf 2 \
  -x264-params weightp=2:b-pyramid=normal:ref=3:nal-hrd=vbr:vbv-maxrate=400:vbv-bufsize=800

# High: 8x8 transforms, custom scaling matrices (raster order, 1 to 64 counted up from a start)
# and deblocking offsets.
counted() { seq -s, "$1" "$(($1 + $2 - 1))"; }
encode high -f lavfi -i "$(pattern 64x48)" -frames:v 3 -c:v libx264 -preset medium \
  -profile:v high -x264-params "8x8dct=1:deblock=-2,1:cqm4iy=$(counted 3 16):cqm4ic=$(counted 5 16):cqm4py=$(counted 7 16):cqm4pc=$(counted 9 16):cqm8i=$(counted 20 64):cqm8p=$(counted 30 64)"

# High 4:4:4 at 10 bits with custom 8x8 matrices, which 4:4:4 sends for each colour.
encode high444 -f lavfi -i "$(pattern 64x48)" -frames:v 2 -pix_fmt yuv444p10le -c:v libx264 \
  -preset medium -x264-params "cqm8i=$(counted 40 64):cqm8p=$(counted 50 64)"

# H.264's default matrices (tables 7-3 and 7-4) in raster order. x264 leaves out a list equal
# to its default, so these streams test that a list left out falls back to the right default.
# Given all four at once, x264 sends some of them flat instead, so they're split over two.
intra4=6,13,20,28,13,20,28,32,20,28,32,37,28,32,37,42
inter4=10,14,20,24,14,20,24,27,20,24,27,30,24,27,30,34
intra8=6,10,13,16,18,23,25,27,10,11,16,18,23,25,27,29,13,16,18,23,25,27,29,31,16,18,23,25,27,29,31,33,18,23,25,27,29,31,33,36,23,25,27,29,31,33,36,38,25,27,29,31,33,36,38,40,27,29,31,33,36,38,40,42
inter8=9,13,15,17,19,21,22,24,13,13,17,19,21,22,24,25,15,17,19,21,22,24,25,27,17,19,21,22,24,25,27,28,19,21,22,24,25,27,28,30,21,22,24,25,27,28,30,32,22,24,25,27,28,30,32,33,24,25,27,28,30,32,33,35
encode defaults-a -f lavfi -i "$(pattern 32x32)" -frames:v 2 -c:v libx264 -preset medium \
  -profile:v high -x264-params "8x8dct=1:cqm4py=$inter4:cqm8i=$intra8"
encode defaults-b -f lavfi -i "$(pattern 32x32)" -frames:v 2 -c:v libx264 -preset medium \
  -profile:v high -x264-params "8x8dct=1:cqm4iy=$intra4:cqm8p=$inter8"

# Interlaced, top field first: MBAFF frames with a bottom field order count delta, B-frames.
encode mbaff -f lavfi -i "$(pattern 64x64)" -frames:v 4 -flags +ildct+ilme -c:v libx264 \
  -preset medium -bf 2 -x264-params tff=1

# Each stream's frames as ffprobe decodes them, in output order, for the order count tests.
for name in baseline main high high444 defaults-a defaults-b mbaff; do
  ffprobe -v error -select_streams v -show_entries frame=pict_type -of csv=p=0 "$name.h264" |
    tr -d '\n' > "$name.frames"
done
