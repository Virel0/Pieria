#!/bin/sh
# Makes the streams the AV1 decoder's tests decode, each a few KB of OBUs in the low overhead
# bitstream format, a temporal unit after another. The svt-* ones are encoded by SVT-AV1
# through ffmpeg as a black box, from ffmpeg's own test sources. The crafted-* ones hold what
# SVT-AV1 doesn't write (128x128 superblocks, the intra edge filter, monochrome, chroma
# palettes, loop filter deltas and more): the crate's own test-only writer makes them, from
# random syntax elements (src/craft.rs).
# Run it from this folder; the files are committed, so this is only needed to change them.
# NAME.crc holds the CRC-32 of each frame dav1d puts out (through ffmpeg's libdav1d), as NV12
# at 8 bits and P010 at 10, in output order. A monochrome stream's holds that of its luma
# alone (gray, or gray10le with each sample in the low ten bits of two bytes), as ffmpeg
# changes the range of monochrome frames when it gives them chroma.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
export SVT_LOG=1
crc() {
  name=$1
  format=$2
  # shellcheck disable=SC2086
  ffmpeg $quiet -c:v libdav1d -i "$name.obu" -noautoscale -fps_mode passthrough \
    -pix_fmt "$format" -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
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

# Every stream so far is of intra frames with the loop filters off.
off=keyint=1:enable-dlf=0:enable-cdef=0:enable-restoration=0:enable-tf=0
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

# Written by the crate's test-only writer (src/craft.rs), which dav1d decodes as it does any
# stream.
AV1_CRAFTED=$(pwd) cargo test --quiet -p pieria-av1dec --lib craft::tests::write_committed_streams \
  -- --ignored
crc crafted-24 nv12
crc crafted-26 nv12
crc crafted-33 gray10le
crc crafted-43 p010le
crc crafted-58 nv12
crc crafted-97 nv12

# A key frame with film grain, which the decoder refuses until it adds grain: no CRC.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=64x64:rate=24" -frames:v 1 -pix_fmt yuv420p \
  -c:v libsvtav1 -preset 8 -svtav1-params "$off:crf=40:scm=0:film-grain=30" -f obu svt-grain.obu
