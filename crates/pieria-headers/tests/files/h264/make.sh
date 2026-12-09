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

# Streams for the decoded picture buffer's tests, without traces: B-pyramids whose B-frames are
# references, unmarked again by memory management operations, with an IDR picture and with an
# open GOP's I picture halfway; five references on a fade in, with the duplicates x264 makes for
# weighted prediction; MBAFF
# with a B-pyramid; and the five-reference stream with three pictures dropped, leaving a gap in
# frame_num.
stream() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet "$@" -bsf:v filter_units=remove_types=6 "$name.h264"
}
pyramid='b-pyramid=normal:keyint=9:min-keyint=9:scenecut=0'
stream pyramid -f lavfi -i "$(pattern 64x48)" -frames:v 18 -c:v libx264 -preset medium -bf 3 \
  -x264-params "$pyramid:ref=4"
stream open-gop -f lavfi -i "$(pattern 64x48)" -frames:v 18 -c:v libx264 -preset medium -bf 3 \
  -x264-params "$pyramid:ref=3:open-gop=1"
stream refs -f lavfi -i "$(pattern 64x48)" -frames:v 12 -vf fade=in:0:12 -c:v libx264 \
  -preset medium -bf 0 -x264-params ref=5:weightp=2
stream interlaced -f lavfi -i "$(pattern 64x64)" -frames:v 10 -flags +ildct+ilme -c:v libx264 \
  -preset medium -bf 2 -x264-params tff=1:b-pyramid=normal:ref=3
# shellcheck disable=SC2086
ffmpeg $quiet -i refs.h264 -c copy -bsf:v "noise=drop='between(n\,4\,6)'" gaps.h264

# For every stream: NAME.order, each frame ffprobe puts out, in output order, as the index of
# its access unit in decoding order (found by its packet's position); and NAME.refs, for each
# picture, the reference pictures ffmpeg's decoder had stored as it began decoding it, as its
# "mmco" debugging prints them: "PICTURE short FRAME_NUM:POC... long FRAME_NUM:POC...". Its
# order counts may be offset by a constant. It prints the stored set again after each frame it
# infers for a gap and once more before marking the picture, so the last set printed before the
# picture's own marking (a marking line straight after a set) is kept.
for name in baseline main high high444 defaults-a defaults-b mbaff pyramid open-gop refs \
  interlaced gaps; do
  ffprobe -v error -show_entries packet=pos -of csv=p=0 "$name.h264" > packets.tmp
  ffprobe -v error -select_streams v -show_entries frame=pkt_pos -of csv=p=0 "$name.h264" |
    awk 'NR == FNR { rank[$1] = NR - 1; next } { printf "%s%s", sep, rank[$1]; sep = " " }
         END { print "" }' packets.tmp - > "$name.order"
  rm packets.tmp
  # Probing the stream decodes its first pictures in a decoder of its own: only the last
  # decoder's lines are kept.
  ffmpeg -hide_banner -threads 1 -debug mmco -i "$name.h264" -f null - 2>&1 |
    awk '/^\[h264 @ / { line[n++] = $0; last = $3 }
         END { for (i = 0; i < n; i++) { split(line[i], f, " ")
               if (f[3] == last) { sub(/^\[h264 @ [^]]*\] /, "", line[i]); print line[i] } } }' |
    awk 'function close_set() { if (open) { last = set; open = 0; ended = 1 } }
         function put() { if (picture) print picture, last }
         /^nal_unit_type: [15]\(/ { close_set(); if (!done) put(); picture++; last = ""; done = 0; next }
         done { next }
         /^short term list:/ { close_set(); set = "short"; open = 1; next }
         open && /^long term list:/ { set = set " long"; next }
         open && /^[0-9]+ fn:[0-9]+ poc:-?[0-9]+/ { sub("fn:", "", $2); sub("poc:", "", $3); set = set " " $2 ":" $3; next }
         { was_set = open; close_set() }
         was_set && /^(no mmco here|mmco)/ { put(); done = 1 }
         END { close_set(); if (!done) put() }' > "$name.refs"
done
