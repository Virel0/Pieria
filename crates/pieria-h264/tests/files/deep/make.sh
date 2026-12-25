#!/bin/sh
# Makes the streams of 9 and 10 bits a sample that `tests/deep.rs` decodes, as `../make.sh` makes
# those of 8: encoded by libx264 through ffmpeg as a black box, as Annex B byte streams with SEI
# units dropped, each a few KB. Run it from this folder; the files are committed, so this is only
# needed to change them. NAME.crc holds the CRC-32 of each picture ffmpeg's decoder puts out, in
# output order, from its C code alone (-cpuflags 0). They are named .264, not .h264, and kept
# apart, as the tests and fuzz target of 8-bit frames take every .h264 beside this folder.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'

# Ten bits (High 10), each picture's CRC-32 taken of P010. The source is 8 bits of testsrc2,
# moving down and across, taken off multiples of 4 by a gradient, so the two low bits are used.
ten="format=yuv420p10le,geq=lum='lum(X,Y)+mod(X+3*Y+N,4)':cb='cb(X,Y)+mod(X+N,4)'"
ten="$ten:cr='cr(X,Y)+mod(Y+N,4)'"
high10() {
  name=$1
  filter=$2
  frames=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=128x96:rate=48,scroll=v=0.02:h=0.03,$filter$ten" -frames:v "$frames" "$@" \
    -c:v libx264 -pix_fmt yuv420p10le -bsf:v filter_units=remove_types=6 -f h264 "$name.264"
}
# CAVLC: B-frames, 8x8 transforms with the JVT matrices, temporal direct prediction, three
# references, explicit weights on a fade.
high10 ten-cavlc fade=in:0:8, 8 -coder 0 -bf 2 \
  -x264-params cqm=jvt:direct=temporal:ref=3:weightp=2:partitions=all:crf=20
# CABAC: a B-pyramid, implicit weights, deblocking offsets, two slices, cropped.
high10 ten-cabac "scale=122x90," 10 -bf 3 \
  -x264-params b-pyramid=normal:ref=4:weightb=1:deblock=3,3:slices=2:partitions=all:crf=24
# QPs below 0 (x264 counts them from QpBdOffset, so its 2 is -10), CAVLC and CABAC, whose levels
# take the longest codes.
high10 ten-low-cavlc "crop=48:32," 2 -coder 0 -x264-params qp=2:keyint=2:bframes=0
high10 ten-low-cabac "crop=48:32," 2 -x264-params qp=2:keyint=2:bframes=0
# Neighbouring macroblocks up to 32 QPs apart, further than 8 bits allow, in CABAC.
high10 ten-steps "" 2 -x264-params aq-mode=1:aq-strength=3:crf=4:keyint=2
# MBAFF frames, CABAC and CAVLC.
high10 ten-mbaff-cabac "tinterlace=interleave_top," 6 -bf 2 -flags +ildct+ilme \
  -x264-params tff=1:level=2.1:direct=temporal:ref=3:crf=22
high10 ten-mbaff-cavlc "tinterlace=interleave_top,fade=in:0:6," 6 -coder 0 -bf 2 \
  -flags +ildct+ilme -x264-params bff=1:level=2.1:weightp=2:cqm=jvt:crf=22
# Fields and frames by turns (PAFF), by the `fields` example as above.
gop="keyint=8:min-keyint=8:scenecut=0:bframes=2:b-adapt=0:b-pyramid=none:ref=3:crf=24"
woven="tinterlace=interleave_top,"
high10 frames "$woven" 8 -x264-params "$gop:fake-interlaced=1"
high10 top "$woven" 8 -vf field=top -coder 0 -x264-params "$gop"
high10 bottom "$woven" 8 -vf field=bottom -coder 0 -x264-params "$gop"
cargo run --quiet --release -p pieria-h264 --example fields -- ten-paff.264 frames.264 \
  top.264 bottom.264 fF
rm frames.264 top.264 bottom.264
for name in ten-cavlc ten-cabac ten-low-cavlc ten-low-cabac ten-steps ten-mbaff-cabac \
  ten-mbaff-cavlc ten-paff; do
  ffmpeg -hide_banner -loglevel error -cpuflags 0 -i "$name.264" -fps_mode passthrough \
    -pix_fmt p010le -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

# Nine bits, which no encoder at hand writes: 10-bit streams whose sequence parameter set says 9
# (the `nine` example). Each picture's CRC-32 is taken of planes of 16-bit numbers.
high10 source "" 6 -coder 0 -bf 2 -x264-params crf=24:ref=2:weightp=2:qpmin=8
cargo run --quiet --release -p pieria-h264 --example nine -- nine-cavlc.264 source.264
high10 source "tinterlace=interleave_top," 6 -bf 2 -flags +ildct+ilme \
  -x264-params tff=1:level=2.1:crf=24:qpmin=8
cargo run --quiet --release -p pieria-h264 --example nine -- nine-mbaff.264 source.264
rm source.264
for name in nine-cavlc nine-mbaff; do
  ffmpeg -hide_banner -loglevel error -cpuflags 0 -i "$name.264" -fps_mode passthrough \
    -pix_fmt yuv420p9le -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' \
    > "$name.crc"
done
