#!/bin/sh
# Makes the files `trickplay`'s and `black-frames`' tests use, with ffmpeg run as a black box,
# and records what ffmpeg makes of them with Melete's own command lines. Run it from this
# folder; the files are committed, so this is only needed to change them. The answers recorded
# come from $FFMPEG, which should be the ffmpeg Melete pins (jellyfin-ffmpeg 8.1.3): other
# versions turn some frames to grey differently (`docs/observations/stills.md`).
set -eu
reference=${FFMPEG:-ffmpeg}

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

# The same frames as MPEG-4 Part 2 in Matroska and AVI, packed there as DivX packs them. AVI stores no
# times, and those ffmpeg gives its frames are one late, so the Matroska file's windows are the
# answers for both.
for name in mpeg4-share-96x64.mkv share.tmp.avi; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
    -c:v mpeg4 -q:v 4 -g 5 -bf 2 $name
done
python3 ../pack_mpeg4.py share.tmp.avi mpeg4-share-96x64.avi 5
rm share.tmp.avi

# The same frames as H.264 in Matroska, an IDR picture every 5 frames with two B-frames between
# references: what `black-frames` measures when H.264 is decoded on the processor.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
  -c:v libx264 -crf 20 -g 5 -bf 2 -bsf:v filter_units=remove_types=6 h264-share-96x64.mkv
# And at 10 bits (High 10), which no GPU decodes: on the processor on every machine.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
  -pix_fmt yuv420p10le -c:v libx264 -crf 20 -g 5 -bf 2 -bsf:v filter_units=remove_types=6 \
  h264-share-10bit-96x64.mkv

# The same frames as H.265 in Matroska, at 8 bits and at 10: a CRA picture every 5 frames in open
# GOPs, whose leading pictures predict across it, with two B-frames between references.
for format in yuv420p yuv420p10le; do
  name=hevc-share-96x64.mkv
  [ $format = yuv420p10le ] && name=hevc-share-10bit-96x64.mkv
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
    -pix_fmt $format -c:v libx265 -x265-params \
    log-level=error:crf=12:keyint=5:min-keyint=5:scenecut=0:b-adapt=0:bframes=2:open-gop=1 \
    -bsf:v 'filter_units=remove_types=39|40' $name
done

# The same frames as AV1 in Matroska, at 8 bits and at 10: a key frame every 5 frames, with hidden
# frames shown later between them.
for format in yuv420p yuv420p10le; do
  name=av1-share-96x64.mkv
  [ $format = yuv420p10le ] && name=av1-share-10bit-96x64.mkv
  # shellcheck disable=SC2086
  SVT_LOG=1 ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
    -pix_fmt $format -c:v libsvtav1 -preset 8 -svtav1-params crf=12:keyint=5:scm=0:enable-tf=0:lp=1 \
    $name
done

# The same frames as VP9 in WebM at 256x144 (NVIDIA's decoders take nothing below 128x128), a
# key frame every 5 frames, with hidden frames in superframes between them.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "nullsrc=size=256x144:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
  -c:v libvpx-vp9 -g 5 -keyint_min 5 -crf 30 -b:v 0 -deadline good -cpu-used 4 vp9-share-256x144.webm

# The same frames as VP8 in WebM, a key frame every 5 frames.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=5:duration=12,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*N\,100)/100)\,16\,235)':cb=128:cr=128" \
  -c:v libvpx -g 5 -keyint_min 5 -crf 10 -b:v 1M -deadline good -cpu-used 0 \
  vp8-share-96x64.webm

# H.264 in open GOPs, an I picture every 3 frames at 10 fps with two B-frames before each, the
# B-frames predicting across it from the GOP before, and an IDR picture 4 s in, where a second
# encode is joined on: `black-frames` leaves out the open GOP's I picture at 3.9 s and the
# B-frames decoded after it, as nothing measured needs them. Frame N's black share names it.
open_gop() {
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "nullsrc=size=96x64:rate=10:duration=4,format=yuv420p,geq=lum='if(lt(Y\,H*mod(7*(N+$1)\,100)/100)\,16\,235)':cb=128:cr=128" \
    -c:v libx264 -crf 20 -bf 2 -x264-params keyint=3:min-keyint=3:scenecut=0:open-gop=1 \
    -bsf:v filter_units=remove_types=6 "$2"
}
open_gop 0 open-a.tmp.mkv
open_gop 40 open-b.tmp.mkv
printf "file 'open-a.tmp.mkv'\nfile 'open-b.tmp.mkv'\n" > open.tmp.txt
# shellcheck disable=SC2086
ffmpeg $quiet -f concat -safe 0 -i open.tmp.txt -c copy h264-open-gop-96x64.mkv
rm open-a.tmp.mkv open-b.tmp.mkv open.tmp.txt

# MPEG-2 with one I-picture, at its start, cut away with the sequence header before it by
# dropping the first 20 transport packets: nothing in it can be decoded.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=5:duration=4 -c:v mpeg2video -q:v 24 -g 100 \
  -bf 0 one-key.tmp.ts
dd if=one-key.tmp.ts of=mpeg2-no-keys-96x64.ts bs=188 skip=20 2>/dev/null
rm one-key.tmp.ts

# H.264 at 96x64 and 6 fps, an IDR picture every 2 s, cut from 1.5 s with -c copy into MP4:
# the cut starts at the keyframe before it, at -1.5 s, which the edit list leaves out.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=6 -t 12 -c:v libx264 -g 12 -bf 3 \
  -bsf:v filter_units=remove_types=6 cut.tmp.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -ss 1.5 -i cut.tmp.mkv -c copy -t 8 h264-cut-96x64.mp4
rm cut.tmp.mkv

# H.265 of the same shape in open GOPs, a CRA picture every 2 s, cut from 3.5 s: the
# cut starts at the CRA picture before it, at -1.5 s, which the edit list leaves out, its leading
# pictures (RASL) stored after it.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=6 -t 12 -c:v libx265 -x265-params \
  log-level=error:crf=34:keyint=12:min-keyint=12:scenecut=0:b-adapt=0:bframes=3:open-gop=1 \
  -bsf:v 'filter_units=remove_types=39|40' cut.tmp.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -ss 3.5 -i cut.tmp.mkv -c copy -t 8 -tag:v hvc1 hevc-cut-96x64.mp4
rm cut.tmp.mkv

# AV1 of the same shape, a key frame every 2 s, cut from 3.5 s: the cut starts at the key frame
# before it, at -1.5 s, which the edit list leaves out.
# shellcheck disable=SC2086
SVT_LOG=1 ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=6 -t 12 -c:v libsvtav1 -preset 8 \
  -svtav1-params crf=60:keyint=12:scm=0:lp=1 cut.tmp.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -ss 3.5 -i cut.tmp.mkv -c copy -t 8 av1-cut-96x64.mp4
rm cut.tmp.mkv

# ffmpeg's grey of flat colours from frames tagged BT.709 and BT.2020, at their own size: 8x8
# patches, patch i at column i mod 32 and row i / 32, of luma 16 + 31 (i mod 8), Cb 16 + 37
# (i / 8 mod 7) and Cr 16 + 37 (i / 56 mod 7).
colours="lum='16+31*mod(floor(X/8)+32*floor(Y/8)\,8)'"
colours="$colours:cb='16+37*mod(floor((floor(X/4)+32*floor(Y/4))/8)\,7)'"
colours="$colours:cr='16+37*mod(floor((floor(X/4)+32*floor(Y/4))/56)\,7)'"
for matrix in bt709 bt2020nc; do
  # shellcheck disable=SC2086
  "$reference" $quiet -f lavfi -i "nullsrc=size=256x104:rate=1:duration=1,format=yuv420p,geq=$colours" \
    -vf "setparams=range=tv:colorspace=$matrix,format=gray" -f rawvideo "grey-$matrix.gray"
done

# Dark MPEG-2 tagged BT.709 at 320x180, two frames a second, its colours near the black level:
# testsrc2's luma times 0.38. Measured at 160 wide, it shrinks by two.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=320x180:rate=2:duration=12,lutyuv=y='val*0.38'" \
  -c:v mpeg2video -q:v 4 -g 4 -bf 1 -color_primaries bt709 -color_trc bt709 -colorspace bt709 \
  mpeg2-dark709-320x180.mkv

# H.265 at 96x64 and 6 fps in two coded video sequences of 3 s, joined with -c copy: the first
# with one temporal sub-layer, its parameter sets in the configuration only; the second with
# two, its own sequence parameter set sent in band before each keyframe, so the Matroska
# configuration names one sub-layer where the stream later has two.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=6:duration=3 -c:v libx265 \
  -x265-params log-level=error:keyint=9:bframes=3:crf=40 one.tmp.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=96x64:rate=6:duration=3,hue=h=90" -c:v libx265 \
  -x265-params log-level=error:keyint=9:bframes=3:crf=40:temporal-layers=2:repeat-headers=1 two.tmp.mkv
printf 'file one.tmp.mkv\nfile two.tmp.mkv\n' > layers.tmp.txt
# shellcheck disable=SC2086
ffmpeg $quiet -f concat -safe 0 -i layers.tmp.txt -c copy hevc-layers-96x64.mkv
rm one.tmp.mkv two.tmp.mkv layers.tmp.txt

# Melete's previews (src/trickplay/making.rs) at a 2-second interval, 3 for the cut: the times
# showinfo logs. 3 for the 10-bit H.264 too, which has keyframes exactly 2 s apart: ffmpeg's
# times are floating-point numbers, by which 8.6 s is a little less than 2 s after 6.6 s.
for f in mpeg2-keys-96x64.ts mpeg2-keys-96x64.mkv h264-cut-96x64.mp4 hevc-cut-96x64.mp4 \
  h264-share-10bit-96x64.mkv av1-cut-96x64.mp4 vp9-share-256x144.webm vp8-share-96x64.webm; do
  interval=2
  case $f in *-cut-* | h264-share-10bit-*) interval=3 ;; esac
  rm -rf sheets && mkdir sheets
  "$reference" -hide_banner -nostdin -v info -skip_frame nokey -i "file:$f" -map 0:v:0 -an -sn -dn \
    -vf "select='isnan(prev_selected_t)+gte(t-prev_selected_t,$interval)',scale=48:32,showinfo,tile=4x2" \
    -fps_mode vfr -q:v 5 -start_number 0 -f image2 sheets/%d.jpg 2>&1 |
    grep -o 'pts_time:[0-9.]*' | cut -d: -f2 > "${f%.*}.${f##*.}.times"
  rm -rf sheets
done

# Melete's black frames (src/segments/ending.rs) over windows of the Matroska copy, and of the
# dark clip: each second's t and pblack. ffmpeg seeks the transport stream to the first keyframe at or after
# the start, and so leaves out its first seconds; Matroska it seeks exactly.
blackframe_all() {
  blackframe_windows "$1" '0 12' '2.3 5' '4 3.5' '7.9 10'
}
blackframe_windows() {
  input=$1
  shift
  for window in "$@"; do
    # shellcheck disable=SC2086
    set -- $window
    printf '%s %s:' "$1" "$2"
    "$reference" -nostdin -hide_banner -nostats -loglevel info -ss "$1" -t "$2" \
      -i "$input" -map 0:v:0 -an -sn -dn \
      -vf 'fps=1,scale=160:-2,format=gray,blackframe=amount=0:threshold=32' -f null - 2>&1 |
      grep -o 'pblack:[0-9]* pts:[0-9]* t:[0-9.]*' |
      awk '{ split($1, p, ":"); split($3, t, ":"); printf " %d=%d", t[2], p[2] }'
    echo
  done
}
blackframe_all mpeg2-share-96x64.mkv > mpeg2-share-96x64.blackframe
blackframe_all mpeg4-share-96x64.mkv > mpeg4-share-96x64.blackframe
blackframe_all h264-share-96x64.mkv > h264-share-96x64.blackframe
blackframe_all h264-share-10bit-96x64.mkv > h264-share-10bit-96x64.blackframe
blackframe_all hevc-share-96x64.mkv > hevc-share-96x64.blackframe
blackframe_all hevc-share-10bit-96x64.mkv > hevc-share-10bit-96x64.blackframe
blackframe_all av1-share-96x64.mkv > av1-share-96x64.blackframe
blackframe_all av1-share-10bit-96x64.mkv > av1-share-10bit-96x64.blackframe
blackframe_windows h264-open-gop-96x64.mkv '0 8' '1.2 5' '2.9 3' '3.3 4' \
  > h264-open-gop-96x64.blackframe
blackframe_all mpeg2-dark709-320x180.mkv > mpeg2-dark709-320x180.blackframe
blackframe_all vp9-share-256x144.webm > vp9-share-256x144.blackframe
blackframe_all vp8-share-96x64.webm > vp8-share-96x64.blackframe

# The share file to be shown a quarter turn counterclockwise, which ffmpeg turns before it measures.
# shellcheck disable=SC2086
ffmpeg $quiet -display_rotation 90 -i h264-share-96x64.mkv -c copy h264-share-turned-96x64.mkv
blackframe_windows h264-share-turned-96x64.mkv '0 12' '2.3 5' > h264-share-turned-96x64.blackframe

# Three of the share files in ASF, which stores when frames are decoded: ffmpeg's decoder shows them later than
# from Matroska.
for name in mpeg4 h264 mpeg2; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -i $name-share-96x64.mkv -map 0:v -c copy -fflags +bitexact $name-share-96x64.wmv
  blackframe_all $name-share-96x64.wmv > $name-share-asf-96x64.blackframe
done
