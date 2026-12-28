#!/bin/sh
# Makes the streams the decoder's tests read, and the checksums they are compared with.
#
# The encoded streams come from libvpx-vp9 through ffmpeg, from synthetic pictures; the
# crafted ones are written by the crate's own test writer (src/craft.rs), which a test run
# with PIERIA_VP9_CRAFT set to a folder leaves there. Each NAME.crc holds a CRC-32 for each
# frame shown, of the frame as NV12 (8 bits), P010 (10) or P012 (12) at its own size, as
# ffmpeg decodes the stream with libvpx, used as a black box: libvpx, because ffmpeg's own
# decoder reads intra-only frames with another frame context than the specification says
# (docs/observations/vp9-cpu-decoder.md).
#
# Needs ffmpeg with libvpx. Run from this folder: sh make.sh
set -eu
quiet="-hide_banner -loglevel error -nostdin -y"

# enc NAME SIZE FRAMES SOURCE-FILTER OPTIONS...
enc() {
  name=$1 size=$2 frames=$3 filter=$4
  shift 4
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=24$filter" -frames:v "$frames" \
    -c:v libvpx-vp9 "$@" -f ivf "$name.ivf"
}

enc lossless 66x34 3 "" -pix_fmt yuv420p -lossless 1 -cpu-used 4
enc altref 96x64 12 "" -pix_fmt yuv420p -cpu-used 1 -auto-alt-ref 1 -lag-in-frames 8 -b:v 40k
enc realtime 96x64 10 "" -pix_fmt yuv420p -deadline realtime -cpu-used 6 -aq-mode 3 \
  -b:v 40k -minrate 40k -maxrate 40k -bufsize 80k
enc noise 64x64 4 ",noise=alls=30:allf=t" -pix_fmt yuv420p -cpu-used 2 -crf 12 -b:v 0
enc twelve 64x48 4 "" -pix_fmt yuv420p12le -cpu-used 3 -crf 20 -b:v 0
enc ten 64x48 6 "" -pix_fmt yuv420p10le -cpu-used 2 -b:v 40k -lag-in-frames 0
enc tiles 520x72 3 "" -pix_fmt yuv420p -cpu-used 5 -tile-columns 1 -tile-rows 2 -b:v 100k
enc one 64x64 4 ",format=yuv444p,crop=1:1" -pix_fmt yuv420p -cpu-used 3 -crf 30 -b:v 0
enc sharp 72x40 6 "" -pix_fmt yuv420p -cpu-used 2 -sharpness 5 -aq-mode 2 -b:v 40k
# Profile 1, which the decoder refuses.
enc four-four-four 16x16 1 "" -pix_fmt yuv444p -cpu-used 5 -b:v 20k

for stream in *.ivf; do
  name=${stream%.ivf}
  [ "$name" = four-four-four ] && continue
  case $name in
    ten | crafted-ten-*) format=p010le ;;
    twelve | crafted-twelve-*) format=p012le ;;
    *) format=nv12 ;;
  esac
  ffmpeg $quiet -c:v libvpx-vp9 -i "$stream" -noautoscale -fps_mode passthrough \
    -pix_fmt "$format" -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
