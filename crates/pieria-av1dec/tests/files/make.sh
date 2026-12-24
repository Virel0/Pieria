#!/bin/sh
# Makes the streams the AV1 decoder's tests decode, each a few KB of OBUs in the low overhead
# bitstream format, a temporal unit after another. The svt-* ones are encoded by SVT-AV1
# through ffmpeg as a black box, from ffmpeg's own test sources. The crafted-* ones hold what
# SVT-AV1 doesn't write (128x128 superblocks, the intra edge filter, monochrome, chroma
# palettes, film grain taken from a reference frame or scaled from luma, frame IDs, two
# temporal layers, and more): the
# crate's own test-only writer makes them, from random syntax elements (src/craft.rs).
# Run it from this folder; the files are committed, so this is only needed to change them.
# NAME.crc holds the CRC-32 of each frame dav1d puts out (through ffmpeg's libdav1d), as NV12
# at 8 bits and P010 at 10, in output order, with the film grain the stream describes. A
# monochrome stream's holds that of its luma alone (gray, or gray10le with each sample in the
# low ten bits of two bytes), as ffmpeg changes the range of monochrome frames when it gives
# them chroma. For the streams with film grain, NAME.plain.crc holds the same without it.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
export SVT_LOG=1
hash() {
  name=$1
  format=$2
  out=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -c:v libdav1d "$@" -i "$name.obu" -noautoscale -fps_mode passthrough \
    -pix_fmt "$format" -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$out"
}
crc() {
  hash "$1" "$2" "$1.crc"
}
# For a stream with film grain: its frames without it too.
grained() {
  crc "$1" "$2"
  hash "$1" "$2" "$1.plain.crc" -export_side_data film_grain
}
svt() {
  name=$1
  source=$2
  frames=$3
  format=$4
  preset=$5
  params=$6
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$source" -frames:v "$frames" -pix_fmt "$format" \
    -c:v libsvtav1 -preset "$preset" -svtav1-params "$params" -f obu "$name.obu"
  case $format in
    *10le) crc "$name" p010le ;;
    *) crc "$name" nv12 ;;
  esac
}

# The loop filters off, to check the prediction and reconstruction by themselves.
filters=enable-dlf=0:enable-cdef=0:enable-restoration=0
off=keyint=1:$filters:enable-tf=0
# Key frames of ordinary video: every partition shape and transform size SVT-AV1 chooses,
# directional modes with angle deltas, chroma from luma, transform types.
svt svt-intra "testsrc2=size=64x64:rate=24" 2 yuv420p 2 "$off:crf=20:scm=0"
# Ten bits, a size that isn't whole blocks, quantizer matrices, and segments.
svt svt-intra10 "testsrc2=size=130x70:rate=24,noise=alls=20:allf=t" 1 yuv420p10le 4 \
  "$off:crf=40:scm=0:enable-qm=1:qm-min=0:aq-mode=1"
# Screen content: palettes with their colour caches.
svt svt-screen "rgbtestsrc=size=128x128:rate=24" 1 yuv420p 2 "$off:crf=20:scm=1:enable-intrabc=0"
# Lossless coding: the Walsh-Hadamard transform.
svt svt-lossless "testsrc2=size=64x48:rate=24" 1 yuv420p 6 "$off:scm=0:lossless=1"
# Intra block copy, on a grid that repeats.
svt svt-intrabc "color=c=white:size=384x256:rate=5,drawgrid=w=24:h=24:t=2:c=black,noise=alls=3" \
  1 yuv420p 2 "$off:crf=25:scm=1:enable-intrabc=1"
# Inter frames each predicting from the frames before: new and stacked vectors, local warps,
# transform size trees, skip blocks.
svt svt-inter "testsrc2=size=64x64:rate=24" 8 yuv420p 4 \
  "$filters:enable-tf=0:crf=30:scm=0:pred-struct=1"
# A pyramid at ten bits over a turning picture: frames decoded ahead of their turn and shown
# later, two reference frames a block, wedges, global motion.
svt svt-pyramid10 "testsrc2=size=96x64:rate=24,rotate=a=t/3" 9 yuv420p10le 3 \
  "$filters:crf=28:scm=0"
# Frames of another size than their reference frames.
svt svt-scaled "testsrc2=size=128x96:rate=24" 8 yuv420p 6 \
  "$filters:crf=35:scm=0:resize-mode=1:resize-denom=12:resize-kf-denom=10"
# The deblocking filter with its narrow and wide filters, and CDEF.
svt svt-filters "testsrc2=size=96x64:rate=24" 6 yuv420p 6 "crf=45:scm=0"
# Loop restoration: the self guided filter, then the Wiener filter after superres.
svt svt-selfguided "testsrc2=size=96x64:rate=24,noise=alls=12:allf=t" 4 yuv420p 2 \
  "crf=50:scm=0:enable-dlf=0:enable-cdef=0:enable-restoration=1"
svt svt-superres "testsrc2=size=128x96:rate=24" 6 yuv420p 6 \
  "crf=45:scm=0:superres-mode=1:superres-denom=12:superres-kf-denom=10"
# Superres at a size that isn't a multiple of 8: SVT-AV1 writes frames of 72x56 in a sequence
# whose largest is 66x50.
svt svt-oversized "testsrc2=size=66x50:rate=24" 5 yuv420p 6 \
  "crf=45:scm=0:superres-mode=1:superres-denom=12:superres-kf-denom=10"
# Film grain at ten bits, its blocks overlapped.
svt svt-grain10 "testsrc2=size=96x64:rate=24" 5 yuv420p10le 6 "crf=45:scm=0:film-grain=20"
grained svt-grain10 p010le

# Written by the crate's test-only writer (src/craft.rs), which dav1d decodes as it does any
# stream. None is a ten-bit colour stream of odd width: ffmpeg leaves the last chroma column
# of such a frame out of P010.
AV1_CRAFTED=$(pwd) cargo test --quiet -p pieria-av1dec --lib craft::tests::write_committed_streams \
  -- --ignored
crc crafted-76 gray
grained crafted-83 gray10le
crc crafted-85 nv12
grained crafted-122 nv12
crc crafted-134 nv12
grained crafted-144 nv12
grained crafted-187 nv12
crc crafted-195 p010le
grained crafted-205 nv12
grained crafted-217 nv12
