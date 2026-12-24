#!/bin/sh
# Makes the streams the HEVC decoder's tests decode, as Annex B byte streams of a few KB each.
# Most are encoded by libx265 through ffmpeg as a black box from ffmpeg's testsrc2, with SEI
# units dropped. The crafted-* ones hold what x265 doesn't write (tiles, dependent slice
# segments, PCM), and the random-* ones what it doesn't write in P and B pictures: the crate's
# own test-only writer makes them, from random syntax elements.
# Run it from this folder; the files are committed, so this is only needed to change them.
# NAME.crc holds the CRC-32 of each picture ffmpeg's decoder puts out, as NV12 at 8 bits and
# P010 at 10, in output order, from its C code alone (-cpuflags 0).
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
crc() {
  name=$1
  format=$2
  # shellcheck disable=SC2086
  ffmpeg $quiet -cpuflags 0 -i "$name.hevc" -fps_mode passthrough -pix_fmt "$format" \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
}
hevc() {
  name=$1
  size=$2
  frames=$3
  format=$4
  params=$5
  shift 5
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=24" -frames:v "$frames" "$@" \
    -pix_fmt "$format" -c:v libx265 -x265-params "log-level=error:$params" \
    -bsf:v filter_units=remove_types=39-40 -f hevc "$name.hevc"
  case $format in
    *10le) crc "$name" p010le ;;
    *) crc "$name" nv12 ;;
  esac
}

# Intra pictures in 64x64 coding tree blocks: every intra block size with strong smoothing,
# transform skip, the default scaling lists, hidden signs, chroma QP offsets, deblocking
# offsets, sample adaptive offset.
hevc intra-64 128x96 2 yuv420p \
  keyint=1:ctu=64:tskip=1:scaling-list=default:cbqpoffs=3:crqpoffs=-4:deblock=2,-3:qp=30
# B pictures in a pyramid, 32x32 coding tree blocks: three references, rectangular and
# asymmetric partitions, explicit weights on a fade, two slices a picture, an open GOP,
# transform trees four deep.
hevc inter-32 128x96 12 yuv420p \
  ctu=32:bframes=3:b-pyramid=1:ref=3:rect=1:amp=1:weightp=1:weightb=1:slices=2:open-gop=1:keyint=8:min-keyint=8:tu-inter-depth=4:tu-intra-depth=4:max-merge=5 \
  -vf fade=in:0:10
# Ten bits in 16x16 coding tree blocks with wavefronts: constrained intra prediction, and
# quantization groups of 8x8 with a QP for each.
hevc main10-16 96x64 8 yuv420p10le \
  ctu=16:bframes=2:ref=2:constrained-intra=1:qg-size=8:aq-mode=3:aq-strength=2:qp=22:keyint=6
# Lossless coding units among the others, which the deblocking filter leaves as they are
# (without sample adaptive offset: see docs/observations/hevc-ffmpeg-loop-filters.md).
hevc lossless 64x48 3 yuv420p ctu=16:bframes=1:cu-lossless=1:no-sao=1:qp=6
# Cropped from whole coding blocks, P pictures only, without temporal vectors or weights.
hevc crop-122x90 122x90 6 yuv420p bframes=0:ref=2:no-temporal-mvp=1:weightp=0:signhide=0

# Tiles, dependent slice segments, PCM and wavefronts with short slices; then long-term
# reference pictures, four prediction blocks in an inter coding unit, and a parallel merge level
# in pictures one coding tree block wide with wavefronts: written by the crate's test-only
# writer (src/craft.rs), which ffmpeg decodes as it does any stream.
HEVC_CRAFTED=$(pwd) cargo test --quiet -p pieria-hevc --lib craft::tests::write_crafted_streams \
  -- --ignored
crc crafted-tiles nv12
crc crafted-uniform-tiles nv12
crc crafted-wavefront-10bit p010le
crc random-long-term nv12
crc random-quarters nv12
crc random-merge-level p010le
crc random-steep nv12
crc random-slice-lists p010le
