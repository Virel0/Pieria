#!/bin/sh
# Makes the MPEG-2 video files the tests decode, and what ffmpeg's decoder makes of each: a
# per-frame checksum list (`-f framecrc`, Adler-32 of each frame's planes). The encodes come from
# ffmpeg's mpeg2video encoder fed testsrc2, a few frames at tiny sizes; the field-picture streams,
# which that encoder can't make, come from the crate's own test writer (`src/synth.rs`), and an
# odd size from the test that writes them. ffmpeg
# decodes the encodes with its floating-point inverse DCT (`-idct faani`), the one of its choices
# closest to Annex A's exact transform, and the test writer's streams with its default, as their
# DC-only blocks give every conforming transform the same samples. Run it from this folder; the
# files are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'

# $1 name, $2 size, $3 frames, then options for the encoder.
encode() {
  name=$1 size=$2 frames=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=25" -frames:v "$frames" -c:v mpeg2video "$@" "$name.m2v"
}

# $1 name, then options for the decoder.
crc() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet -threads 1 "$@" -i "$name.m2v" -f framecrc - | grep -v '^#' > "$name.crc"
}

encode progressive 64x48 9 -g 6 -bf 2 -q:v 6
encode interlaced 64x64 9 -g 6 -bf 2 -q:v 6 -vf setfield=tff -flags +ilme+ildct
encode alternate 64x48 9 -g 6 -bf 2 -q:v 3 -qmax 28 -alternate_scan 1 -intra_vlc 1 \
  -non_linear_quant 1 -intra_dc_precision 2 \
  -intra_matrix 8,12,14,16,18,20,22,24,12,14,16,18,20,22,24,26,14,16,18,20,22,24,26,28,16,18,20,22,24,26,28,30,18,20,22,24,26,28,30,32,20,22,24,26,28,30,32,34,22,24,26,28,30,32,34,36,24,26,28,30,32,34,36,38 \
  -inter_matrix 20,20,20,20,20,20,20,20,20,20,20,20,20,20,20,20,20,20,24,24,24,24,24,24,20,20,24,24,24,24,24,24,20,20,24,24,28,28,28,28,20,20,24,24,28,28,28,28,20,20,24,24,28,28,32,32,20,20,24,24,28,28,32,32
encode yuv422 64x48 9 -g 6 -bf 2 -q:v 6 -pix_fmt yuv422p -vf setfield=bff -flags +ilme+ildct
encode odd 50x38 9 -g 6 -bf 2 -q:v 6
# MPEG-1, and at its finest, whose levels take escapes of both lengths.
encode mpeg1 64x48 9 -g 6 -bf 2 -q:v 6 -c:v mpeg1video -f mpeg1video
encode mpeg1-escapes 64x48 5 -g 4 -bf 1 -q:v 1 -qmin 1 -vf noise=alls=60:all_seed=1 \
  -c:v mpeg1video -f mpeg1video
for name in progressive interlaced alternate yuv422 odd mpeg1 mpeg1-escapes; do
  crc "$name" -idct faani
done

# The test writer's streams (field pictures, dual-prime and 16 x 8 prediction, MPEG-1's slices), and odd.m2v with
# its sequence headers set to 49 x 37, as ffmpeg's encoder makes only even sizes.
(cd ../.. && cargo test --release --lib -- --ignored write_synthetic_streams)
for name in fields fields-422 mpeg1-slices; do
  crc "$name"
done
crc odd-49x37 -idct faani
