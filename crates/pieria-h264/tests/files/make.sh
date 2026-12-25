#!/bin/sh
# Makes the streams the CPU decoder's tests decode, encoded by libx264 through ffmpeg as a black
# box from ffmpeg's testsrc2, as Annex B byte streams with SEI units dropped, each a few KB.
# Run it from this folder; the files are committed, so this is only needed to change them.
# NAME.crc holds the CRC-32 of each picture ffmpeg's decoder puts out, as NV12, in output order,
# from its C code alone (-cpuflags 0), so weighted prediction is compared with C, not assembly.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
h264() {
  name=$1
  size=$2
  frames=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=24" -frames:v "$frames" "$@" \
    -c:v libx264 -bsf:v filter_units=remove_types=6 -f h264 "$name.h264"
}

# Intra only, CAVLC, without the deblocking filter.
h264 cavlc-intra-nodb 128x96 3 -profile:v baseline -x264-params keyint=1:no-deblock=1
# Intra only, CAVLC, constrained intra prediction.
h264 cavlc-intra 128x96 3 -profile:v baseline -x264-params keyint=1:constrained-intra=1
# CAVLC Main: B-frames, three slices a picture, three references, weighted P prediction on a
# fade, every partition size.
h264 cavlc-main 128x96 10 -vf fade=in:0:10 -profile:v main -coder 0 -bf 2 \
  -x264-params slices=3:ref=3:weightp=2:partitions=all
# CAVLC High: 8x8 transforms, the JVT scaling matrices, temporal direct prediction.
h264 cavlc-high 128x96 10 -profile:v high -coder 0 -bf 2 -x264-params cqm=jvt:direct=temporal
# CABAC High: a B-pyramid, temporal direct prediction, four references, every partition size,
# deblocking offsets.
h264 cabac-temporal 128x96 12 -bf 3 \
  -x264-params b-pyramid=normal:direct=temporal:ref=4:partitions=all:deblock=-2,2
# CABAC High: explicit weights in P pictures and implicit ones in B pictures, on a fade.
h264 cabac-weights 128x96 10 -vf fade=in:0:10 -bf 2 -x264-params weightp=2:weightb=1
# CABAC with cabac_init_idc 1, without 8x8 transforms.
h264 cabac-idc1 128x96 8 -bf 2 -x264-params cabac-idc=1:8x8dct=0
# Cropped from whole macroblocks, coded as possibly interlaced but in progressive frames.
h264 crop-122x92 122x92 6 -profile:v high -coder 0 -bf 2 -x264-params fake-interlaced=1
# CABAC with cabac_init_idc 2, with and without 8x8 transforms, and 1 with them.
h264 cabac-idc2 64x48 2 -bf 0 -x264-params cabac-idc=2
h264 cabac-idc2-4x4 128x96 8 -bf 2 -x264-params cabac-idc=2:8x8dct=0
h264 cabac-idc1-8x8 128x96 8 -bf 2 -x264-params cabac-idc=1
# Three streams joined, 128x96, 96x64, then 128x96 again, each with B-frames waiting at the
# IDR picture that changes the size.
h264 part-a 128x96 6 -profile:v main -coder 0 -bf 2
h264 part-b 96x64 6 -profile:v main -coder 0 -bf 2
cat part-a.h264 part-b.h264 part-a.h264 > joined-a-b-a.h264
rm part-a.h264 part-b.h264

# Field pictures (PAFF), which no encoder at hand writes, crafted by the `fields` example from
# three encodes of one interlaced source (two fields of 48 frames a second woven into each
# frame): one at full height coded as possibly interlaced, whose sequence parameter set the
# stream takes and whose pictures it may take as frames, and CAVLC encodes of the top and bottom
# fields at half height, whose pictures it takes as fields. Each needs the same pictures in the
# same order, so every encode has a fixed GOP without B-pyramids. See the example for how the
# headers are written; the fields' coefficients are read in field scan, so they decode near the
# source but not to it.
fields() {
  name=$1
  size=$2
  frames=$3
  keyint=$4
  filter=$5
  params=$6
  craft=$7
  src="testsrc2=size=$size:rate=48,tinterlace=interleave_top,$filter"
  gop="keyint=$keyint:min-keyint=$keyint:scenecut=0:bframes=2:b-adapt=0:b-pyramid=none:ref=3"
  gop="$gop:$params"
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$src" -frames:v "$frames" -c:v libx264 \
    -x264-params "$gop:fake-interlaced=1" -bsf:v filter_units=remove_types=6 -f h264 frames.tmp
  for parity in top bottom; do
    # shellcheck disable=SC2086
    ffmpeg $quiet -f lavfi -i "$src" -frames:v "$frames" -vf field=$parity -c:v libx264 \
      -coder 0 -x264-params "$gop" -bsf:v filter_units=remove_types=6 -f h264 "$parity.tmp"
  done
  # shellcheck disable=SC2086
  cargo run --quiet --release -p pieria-h264 --example fields -- "$name.h264" frames.tmp \
    top.tmp bottom.tmp $craft
  rm frames.tmp top.tmp bottom.tmp
}
# Fields only, spatial direct prediction, 8x8 transforms with the JVT matrices; the second field
# of each P frame predicting from its first.
fields paff-fields 128x96 12 12 null direct=spatial:8x8dct=1:cqm=jvt "f cross"
# Fields and frames by turns (CABAC frames, CAVLC fields), temporal direct prediction between
# them both ways, explicit weights in P pictures and implicit ones in B, two slices a picture.
fields paff-mixed 128x96 12 12 fade=in:0:10 direct=temporal:weightb=1:weightp=2:slices=2 fF
# A lone field: the second field of the last B frame before the second IDR picture left out.
fields paff-unpaired 128x96 12 6 null direct=spatial "f drop=5"

# MBAFF frames, from x264 coding an interlaced source as such (each pair of macroblocks a frame
# or a field pair as it chooses). CABAC: a B-pyramid, temporal direct prediction, four
# references, every partition size, implicit weights, deblocking offsets.
mbaff() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=128x96:rate=48,tinterlace=interleave_top" "$@" \
    -flags +ildct+ilme -c:v libx264 -bsf:v filter_units=remove_types=6 -f h264 "$name.h264"
}
mbaff mbaff-cabac -frames:v 12 -bf 3 \
  -x264-params tff=1:b-pyramid=normal:direct=temporal:ref=4:partitions=all:weightb=1:deblock=-2,2
# CAVLC, bottom field first: three slices a picture, spatial direct prediction, 8x8 transforms
# with the JVT matrices, explicit weights on a fade. (With constrained intra prediction, x264
# codes intra modes ffmpeg's decoder takes for errors, where a frame macroblock's left samples
# come from a field pair of an intra and an inter macroblock.)
mbaff mbaff-cavlc -frames:v 12 -vf fade=in:0:12 -coder 0 -bf 2 \
  -x264-params bff=1:slices=3:8x8dct=1:cqm=jvt:weightp=2
# MBAFF frames (CABAC) and field pairs (CAVLC) by turns, temporal direct prediction between them
# both ways: the `fields` example with MBAFF frames as its frames.
fields_from() {
  name=$1
  craft=$2
  src="testsrc2=size=128x96:rate=48,tinterlace=interleave_top"
  gop="keyint=12:min-keyint=12:scenecut=0:bframes=2:b-adapt=0:b-pyramid=none:ref=3"
  gop="$gop:direct=temporal"
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$src" -frames:v 12 -flags +ildct+ilme -c:v libx264 \
    -x264-params "$gop:tff=1" -bsf:v filter_units=remove_types=6 -f h264 frames.tmp
  for parity in top bottom; do
    # shellcheck disable=SC2086
    ffmpeg $quiet -f lavfi -i "$src" -frames:v 12 -vf field=$parity -c:v libx264 -coder 0 \
      -x264-params "$gop" -bsf:v filter_units=remove_types=6 -f h264 "$parity.tmp"
  done
  cargo run --quiet --release -p pieria-h264 --example fields -- "$name.h264" frames.tmp \
    top.tmp bottom.tmp "$craft"
  rm frames.tmp top.tmp bottom.tmp
}
fields_from mbaff-paff fF

# Cb and Cr scaled apart, which no encoder at hand writes: CABAC High with 8x8 transforms and
# B-frames, its picture parameter set written anew by the `chroma` example with chroma QP
# offsets -4 (Cb) and 5 (Cr) and eight scaling lists of its own, Cb's and Cr's apart. A decoder
# taking Cr's list, QP or deblocking tC0 from Cb's gives other pictures.
h264 chroma-source 128x96 10 -bf 2 -x264-params 8x8dct=1:qp=30:ref=2
cargo run --quiet --release -p pieria-h264 --example chroma -- chroma-offsets.h264 \
  chroma-source.h264 -4 5
rm chroma-source.h264

for name in cavlc-intra-nodb cavlc-intra cavlc-main cavlc-high cabac-temporal cabac-weights \
  cabac-idc1 crop-122x92 cabac-idc2 cabac-idc2-4x4 cabac-idc1-8x8 joined-a-b-a paff-fields \
  paff-mixed paff-unpaired mbaff-cabac mbaff-cavlc mbaff-paff chroma-offsets; do
  ffmpeg -hide_banner -loglevel error -cpuflags 0 -i "$name.h264" -fps_mode passthrough \
    -noautoscale -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

# Taller than wide, 24 macroblock rows: pictures on threads wait for rows of their references
# far from the top. CABAC with B-frames, moving down and across.
ffmpeg $quiet -f lavfi -i "testsrc2=size=64x384:rate=24" -frames:v 10 \
  -vf "scroll=v=0.05:h=0.02" -bf 2 -x264-params ref=3:me=umh:merange=48 \
  -c:v libx264 -bsf:v filter_units=remove_types=6 -f h264 tall-64x384.h264
ffmpeg -hide_banner -loglevel error -cpuflags 0 -i tall-64x384.h264 -fps_mode passthrough \
  -noautoscale -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' \
  > tall-64x384.crc

# Tall interlaced pictures, 24 macroblock rows (12 pairs, 12 rows a field), more than a
# worker lets go of at once, so on threads its window of rows moves down while pictures predict
# from far below: MBAFF frames (CABAC, a B-pyramid), and field pairs (CAVLC) and MBAFF frames
# by turns. Both code the frames interlaced outright (`+ildct+ilme`), so frame_mbs_only_flag is 0
# whatever a libx264 would choose for so small a picture, at level 2.1, the lowest that allows
# it.
tall="testsrc2=size=48x384:rate=48,scroll=v=0.05:h=0.02,tinterlace=interleave_top"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tall" -frames:v 8 -bf 3 -flags +ildct+ilme -c:v libx264 \
  -x264-params tff=1:level=2.1:b-pyramid=normal:ref=3:me=umh:merange=48:crf=32 \
  -bsf:v filter_units=remove_types=6 -f h264 mbaff-tall.h264
gop="keyint=8:min-keyint=8:scenecut=0:bframes=2:b-adapt=0:b-pyramid=none:ref=3"
gop="$gop:direct=spatial:crf=32"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tall" -frames:v 8 -c:v libx264 \
  -flags +ildct+ilme -x264-params "$gop:tff=1:level=2.1" -bsf:v filter_units=remove_types=6 \
  -f h264 frames.tmp
for parity in top bottom; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$tall" -frames:v 8 -vf field=$parity -c:v libx264 -coder 0 \
    -x264-params "$gop" -bsf:v filter_units=remove_types=6 -f h264 "$parity.tmp"
done
cargo run --quiet --release -p pieria-h264 --example fields -- paff-tall.h264 frames.tmp \
  top.tmp bottom.tmp fF
rm frames.tmp top.tmp bottom.tmp
for name in mbaff-tall paff-tall; do
  ffmpeg -hide_banner -loglevel error -cpuflags 0 -i "$name.h264" -fps_mode passthrough \
    -noautoscale -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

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
    -c:v libx264 -pix_fmt yuv420p10le -bsf:v filter_units=remove_types=6 -f h264 "$name.h264"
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
cargo run --quiet --release -p pieria-h264 --example fields -- ten-paff.h264 frames.h264 \
  top.h264 bottom.h264 fF
rm frames.h264 top.h264 bottom.h264
for name in ten-cavlc ten-cabac ten-low-cavlc ten-low-cabac ten-steps ten-mbaff-cabac \
  ten-mbaff-cavlc ten-paff; do
  ffmpeg -hide_banner -loglevel error -cpuflags 0 -i "$name.h264" -fps_mode passthrough \
    -pix_fmt p010le -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

# Nine bits, which no encoder at hand writes: 10-bit streams whose sequence parameter set says 9
# (the `nine` example). Each picture's CRC-32 is taken of planes of 16-bit numbers.
high10 source "" 6 -coder 0 -bf 2 -x264-params crf=24:ref=2:weightp=2:qpmin=8
cargo run --quiet --release -p pieria-h264 --example nine -- nine-cavlc.h264 source.h264
high10 source "tinterlace=interleave_top," 6 -bf 2 -flags +ildct+ilme \
  -x264-params tff=1:level=2.1:crf=24:qpmin=8
cargo run --quiet --release -p pieria-h264 --example nine -- nine-mbaff.h264 source.h264
rm source.h264
for name in nine-cavlc nine-mbaff; do
  ffmpeg -hide_banner -loglevel error -cpuflags 0 -i "$name.h264" -fps_mode passthrough \
    -pix_fmt yuv420p9le -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' \
    > "$name.crc"
done
