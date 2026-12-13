#!/bin/sh
# Makes the streams the CPU decoder's tests decode, encoded by libx264 through ffmpeg as a black
# box from ffmpeg's testsrc2, as Annex B byte streams with SEI units dropped, each a few KB.
# Run it from this folder; the files are committed, so this is only needed to change them.
# NAME.crc holds the CRC-32 of each picture ffmpeg's decoder puts out, as NV12, in output order.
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
# Cropped from whole macroblocks, coded as possibly interlaced but in progressive frames.
h264 crop-122x92 122x92 6 -profile:v high -coder 0 -bf 2 -x264-params fake-interlaced=1
# Three streams joined, 128x96, 96x64, then 128x96 again, each with B-frames waiting at the
# IDR picture that changes the size.
h264 part-a 128x96 6 -profile:v main -coder 0 -bf 2
h264 part-b 96x64 6 -profile:v main -coder 0 -bf 2
cat part-a.h264 part-b.h264 part-a.h264 > joined-a-b-a.h264
rm part-a.h264 part-b.h264

for name in cavlc-intra-nodb cavlc-intra cavlc-main cavlc-high crop-122x92 joined-a-b-a; do
  ffmpeg -hide_banner -loglevel error -i "$name.h264" -fps_mode passthrough -noautoscale \
    -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
