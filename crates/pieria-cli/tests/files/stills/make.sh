#!/bin/sh
# Makes the files `trickplay`'s and `black-frames`' tests use, with ffmpeg run as a black box,
# and records what ffmpeg makes of them with Melete's own command lines. Run it from this
# folder; the files are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'

# MPEG-2 video of testsrc2 at 96x64 and 5 fps, 12 seconds, an I-picture every 5 frames with two
# B-pictures between references, starting half a second after a second of MP2 sound, in a
# transport stream; then copied into Matroska.
# shellcheck disable=SC2086
ffmpeg $quiet -itsoffset 0.5 -f lavfi -i testsrc2=size=96x64:rate=5:duration=12 \
  -f lavfi -i sine=duration=1:sample_rate=16000 -map 0:v -map 1:a -c:v mpeg2video -q:v 24 -g 5 \
  -bf 2 -c:a mp2 -b:a 32k -ac 1 mpeg2-keys-96x64.ts
# shellcheck disable=SC2086
ffmpeg $quiet -i mpeg2-keys-96x64.ts -c copy mpeg2-keys-96x64.mkv

# MPEG-2 of the same shape whose frame N has the top (7N mod 100) percent of its rows black and
# the rest white, so the black share names the frame each second is measured on.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
  -c:v mpeg2video -q:v 4 -g 5 -bf 2 mpeg2-share-96x64.ts
# shellcheck disable=SC2086
ffmpeg $quiet -i mpeg2-share-96x64.ts -c copy mpeg2-share-96x64.mkv

# Melete's previews (src/trickplay/making.rs) at a 2-second interval: the times showinfo logs.
for f in mpeg2-keys-96x64.ts mpeg2-keys-96x64.mkv; do
  rm -rf sheets && mkdir sheets
  ffmpeg -hide_banner -nostdin -v info -skip_frame nokey -i "file:$f" -map 0:v:0 -an -sn -dn \
    -vf "select='isnan(prev_selected_t)+gte(t-prev_selected_t,2)',scale=48:32,showinfo,tile=4x2" \
    -fps_mode vfr -q:v 5 -start_number 0 -f image2 sheets/%d.jpg 2>&1 |
    grep -o 'pts_time:[0-9.]*' | cut -d: -f2 > "${f%.*}.${f##*.}.times"
  rm -rf sheets
done

# Melete's black frames (src/segments/ending.rs) over windows of the Matroska copy: each
# second's t and pblack. ffmpeg seeks the transport stream to the first keyframe at or after
# the start, and so leaves out its first seconds; Matroska it seeks exactly.
for window in '0 12' '2.3 5' '4 3.5' '7.9 10'; do
  set -- $window
  printf '%s %s:' "$1" "$2"
  ffmpeg -nostdin -hide_banner -nostats -loglevel info -ss "$1" -t "$2" \
    -i mpeg2-share-96x64.mkv -map 0:v:0 -an -sn -dn \
    -vf 'fps=1,scale=160:-2,format=gray,blackframe=amount=0:threshold=32' -f null - 2>&1 |
    grep -o 'pblack:[0-9]* pts:[0-9]* t:[0-9.]*' |
    awk '{ split($1, p, ":"); split($3, t, ":"); printf " %d=%d", t[2], p[2] }'
  echo
done > mpeg2-share-96x64.blackframe
