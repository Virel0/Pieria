#!/bin/sh
# Makes the streams the decoder's tests read, and the checksums they are compared with.
#
# The encoded streams come from libvpx through ffmpeg, from synthetic pictures; the crafted ones are
# written by the crate's own test writer (src/craft.rs), which a test run with PIERIA_VP8_CRAFT set to
# a folder leaves there. Each NAME.crc holds a CRC-32 for each frame shown, of the frame as NV12 at
# its own size, as ffmpeg decodes the stream with libvpx, used as a black box: libvpx, because
# ffmpeg's own decoder keeps segments, and copies golden and altref frames, another way
# (docs/observations/vp8.md).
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
    -pix_fmt yuv420p -c:v libvpx "$@" -f ivf "$name.ivf"
}

# In a second pass libvpx makes altref frames, which are never shown.
for pass in 1 2; do
  enc altref 96x64 40 "" -cpu-used 0 -auto-alt-ref 1 -lag-in-frames 25 -b:v 60k -pass "$pass" \
    -passlogfile altref.tmp
done
rm altref.tmp-0.log
enc parts 176x144 5 "" -cpu-used 3 -slices 4 -b:v 200k -lag-in-frames 0
enc realtime 96x64 10 "" -deadline realtime -cpu-used -6 -b:v 40k -noise-sensitivity 0
# The sources give even sizes only.
enc odd 80x48 6 ",format=yuv444p,crop=65:35" -cpu-used 0 -b:v 60k
enc noise 48x48 4 ",noise=alls=40:allf=t" -cpu-used 1 -qmin 0 -qmax 4 -b:v 4M
enc one 48x48 3 ",format=yuv444p,crop=1:1" -cpu-used 3 -b:v 20k
for profile in 1 2 3; do
  enc "profile$profile" 80x48 6 "" -profile:v "$profile" -cpu-used 1 -b:v 60k
done

for stream in *.ivf; do
  ffmpeg $quiet -c:v libvpx -i "$stream" -noautoscale -fps_mode passthrough \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' \
    > "${stream%.ivf}.crc"
done
