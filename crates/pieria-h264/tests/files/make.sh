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
# Refused until the contexts of cabac_init_idc 2, and 1's 8x8 contexts, are checked against the
# specification's text: idc 2 with and without 8x8 transforms, idc 1 with them.
h264 cabac-idc2 64x48 2 -bf 0 -x264-params cabac-idc=2
h264 cabac-idc2-4x4 128x96 8 -bf 2 -x264-params cabac-idc=2:8x8dct=0
h264 cabac-idc1-8x8 128x96 8 -bf 2 -x264-params cabac-idc=1
# Three streams joined, 128x96, 96x64, then 128x96 again, each with B-frames waiting at the
# IDR picture that changes the size.
h264 part-a 128x96 6 -profile:v main -coder 0 -bf 2
h264 part-b 96x64 6 -profile:v main -coder 0 -bf 2
cat part-a.h264 part-b.h264 part-a.h264 > joined-a-b-a.h264
rm part-a.h264 part-b.h264

for name in cavlc-intra-nodb cavlc-intra cavlc-main cavlc-high cabac-temporal cabac-weights \
  cabac-idc1 crop-122x92 cabac-idc2 cabac-idc2-4x4 cabac-idc1-8x8 joined-a-b-a; do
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
