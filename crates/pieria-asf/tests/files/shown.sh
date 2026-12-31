#!/bin/sh
# Makes the ASF files in shown/, which the tests of when frames are shown read: a second or less of
# test pictures in each codec Pieria decodes, with B-frames and without, copied as ffmpeg writes
# them, and by shown.py what ffmpeg doesn't write. expected-frames.txt then holds when ffprobe's
# decoder shows each frame, in milliseconds (N/A for the last ones, which it doesn't time). Run it
# from this folder, after make.sh.
set -eu

quiet='-hide_banner -loglevel error -y'
exact='-fflags +bitexact -flags +bitexact -threads 1'

# make NAME [FFMPEG OPTIONS...]
make() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=25:duration=0.8 -pix_fmt yuv420p "$@" $exact "shown/$name"
}

make h264.wmv -c:v libx264 -bf 3 -b_strategy 0 -g 8
make h264-none.wmv -c:v libx264 -bf 0 -g 8
make hevc.h265 -c:v libx265 -x265-params log-level=error:bframes=3:b-adapt=0:keyint=8:info=0
make mpeg4.wmv -c:v mpeg4 -bf 2 -g 8
make mpeg4-none.wmv -c:v mpeg4 -g 8
make mpeg2.wmv -c:v mpeg2video -bf 2 -g 8
make mpeg2-none.wmv -c:v mpeg2video -g 8
make mpeg1.wmv -c:v mpeg1video -bf 2 -g 8
make vp8.wmv -c:v libvpx -g 8
make vp9.wmv -c:v libvpx-vp9 -g 8
make av1.wmv -c:v libsvtav1 -g 8 -svtav1-params lp=1
# A packed bitstream, whose empty frames ffmpeg leaves out.
# shellcheck disable=SC2086
ffmpeg $quiet -i ../../../pieria-cli/tests/files/mpeg4-packed-empty-96x64.avi -c copy $exact shown/mpeg4-packed.wmv
python3 shown.py
rm shown/hevc.h265

: > expected-frames.txt
for f in shown/*.wmv; do
  printf '%s' "${f#shown/}" >> expected-frames.txt
  ffprobe -v error -select_streams v -show_entries frame=best_effort_timestamp -of csv=p=0 "$f" |
    awk -F, '{ printf " %s", $1 }' >> expected-frames.txt
  echo >> expected-frames.txt
done
