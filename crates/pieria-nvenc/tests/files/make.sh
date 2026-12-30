#!/bin/sh
# Makes the AV1 streams of odd sizes the NVDEC GPU test decodes, encoded by SVT-AV1 through
# ffmpeg as a black box from ffmpeg's testsrc (testsrc2 rounds its size down to even), as OBUs in
# the low overhead format: six frames, a key frame then inter frames, at 255x143 and 1279x719.
# Each has NAME.crc beside it: the CRC-32 of each frame ffmpeg's libdav1d decoder puts out, as
# NV12 with its chroma rounded up, in output order. Run it from this folder; the files are
# committed, so this is only needed to change them.
set -eu

for size in 255x143 1279x719; do
  name="av1-odd-$size"
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc=size=$size:rate=24" -frames:v 6 \
    -pix_fmt yuv420p -c:v libsvtav1 -preset 8 -svtav1-params crf=50:keyint=6 -f obu "$name.obu" 2>&1 |
    grep -v '^Svt' || true
  ffmpeg -hide_banner -loglevel error -c:v libdav1d -i "$name.obu" -fps_mode passthrough \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

# The AV1 streams the checks on NVENC's AV1 output are tested on: a key frame then an inter
# frame, each shown as it's decoded (SVT-AV1's low delay), twice, at 8 and 10 bits, as NVENC
# encodes two segments of two pictures.
for depth in 8 10; do
  format=yuv420p
  [ "$depth" = 10 ] && format=yuv420p10le
  ffmpeg -hide_banner -loglevel error -y -bitexact -f lavfi -i testsrc2=size=64x64:rate=30 \
    -frames:v 4 -pix_fmt "$format" -c:v libsvtav1 -preset 12 -crf 60 -g 2 \
    -svtav1-params pred-struct=1:enable-tf=0 -f obu "av1-ipp-$depth-64x64.obu" 2>&1 |
    grep -v '^Svt' || true
done

# The H.265 streams the checks on NVENC's H.265 output are tested on: Main and Main 10, an IDR
# picture then a P picture, no B pictures, at 64x48.
for profile in main main10; do
  format=yuv420p
  [ "$profile" = main10 ] && format=yuv420p10le
  ffmpeg -hide_banner -loglevel error -y -bitexact -f lavfi -i testsrc2=size=64x48:rate=30 \
    -frames:v 2 -pix_fmt "$format" -c:v libx265 -preset ultrafast -crf 40 \
    -x265-params log-level=error:info=0:bframes=0:keyint=2 "hevc-$profile-64x48.h265"
done

# An H.264 stream whose window starts inside its pictures: `pieria-gpu`'s pyramid stream with 8
# samples cut on the left, 4 at the top, 8 on the right and 12 at the bottom, 160x128. Its .crc
# holds the CRC-32 of each picture ffmpeg's own decoder puts out, as NV12, in output order.
ffmpeg -hide_banner -loglevel error -y -bitexact -i ../../../pieria-gpu/tests/files/pyramid-176x144.h264 \
  -c copy -bsf:v h264_metadata=crop_left=8:crop_right=8:crop_top=4:crop_bottom=12 h264-window-160x128.h264
ffmpeg -hide_banner -loglevel error -i h264-window-160x128.h264 -fps_mode passthrough \
  -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > h264-window-160x128.crc

# One reference and no B pictures, picture 6 dropped: the picture after the gap in frame_num goes into
# the slot of the picture that stands in for the missing one, which it refers to.
ffmpeg -hide_banner -loglevel error -y -bitexact -f lavfi -i testsrc2=size=176x144:rate=24 \
  -frames:v 12 -pix_fmt yuv420p -c:v libx264 -threads 1 -x264-params ref=1:bframes=0:slices=1 \
  -bsf:v 'filter_units=remove_types=6' whole.h264
ffmpeg -hide_banner -loglevel error -y -bitexact -i whole.h264 -c copy \
  -bsf:v "noise=drop='eq(n\,6)'" h264-lost-176x144.h264
rm whole.h264
ffmpeg -hide_banner -loglevel error -i h264-lost-176x144.h264 -fps_mode passthrough \
  -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > h264-lost-176x144.crc

# What `pieria-vaapi`'s h264-gaps-176x144 decodes to where each picture missing after its fourth is the
# one before it: ffmpeg's pictures of the stream with those three written out, without them. ffmpeg's
# own of the stream as it is differ by a few samples from the fifth on, which H.264 leaves undefined.
python3 fill-gap.py ../../../pieria-vaapi/tests/files/h264-gaps-176x144.h264 filled.h264
ffmpeg -hide_banner -loglevel error -i filled.h264 -fps_mode passthrough -pix_fmt nv12 \
  -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' | sed 5,7d > h264-gaps-filled-176x144.crc
rm filled.h264

# `pieria-cli`'s MPEG-2 test streams, taken out of Matroska: open groups of pictures, and interlaced
# frames.
for name in open-gop interlaced; do
  ffmpeg -hide_banner -loglevel error -y -bitexact -i "../../../pieria-cli/tests/files/mpeg2-$name-176x144.mkv" \
    -c copy -f mpeg2video "mpeg2-$name-176x144.m2v"
done
