#!/bin/sh
# Makes the H.264 streams the GPU tests use, encoded by libx264 through ffmpeg as a black box
# from ffmpeg's testsrc2, as Annex B byte streams. Run it from this folder; the files are
# committed, so this is only needed to change them.
#
# high-176x144.h264, which the encoder's output checks are tested on: three pictures at 176x144,
# High profile, an IDR picture then P pictures (no B pictures).
#
# For the decoder: the same stream; a B-pyramid with four references, explicit weights for P
# pictures and implicit ones for B pictures; and interlaced frames (MBAFF) with B pictures. Each
# has NAME.crc beside it: the CRC-32 of each picture ffmpeg's decoder puts out, as NV12, in
# output order, which the decoder's GPU test compares its pictures with.
set -eu

ffmpeg -hide_banner -loglevel error -y -f lavfi -i testsrc2=size=176x144:rate=15 -frames:v 3 \
  -c:v libx264 -profile:v high -bf 0 -g 3 -x264-params ref=1 high-176x144.h264

source='testsrc2=size=176x144:rate=24'
quiet='-hide_banner -loglevel error -y -bitexact'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 12 -vf fade=in:0:12 -c:v libx264 -profile:v high \
  -bf 3 -x264-params b-pyramid=normal:ref=4:weightp=2:weightb=1 \
  -bsf:v filter_units=remove_types=6 pyramid-176x144.h264
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 8 -flags +ildct+ilme -c:v libx264 -profile:v high \
  -bf 2 -x264-params tff=1:ref=3 -bsf:v filter_units=remove_types=6 mbaff-176x144.h264

for name in high-176x144 pyramid-176x144 mbaff-176x144; do
  ffmpeg -hide_banner -loglevel error -i "$name.h264" -fps_mode passthrough -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

# The H.265 streams the decoder's GPU test uses, made by libx265 the same way at 176x144 (the
# smallest size NVIDIA's driver decodes H.265 at is 144x144), SEI units dropped. NAME.crc holds
# the CRC-32 of each picture ffmpeg's decoder puts out, as NV12 or, at 10 bits, P010.
x265='info=0:log-level=error'
hevc() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$source" "$@" -bsf:v 'filter_units=remove_types=39|40' -f hevc \
    "$name.h265"
}
# Open GOPs: B-pyramids of three B-frames, a CRA picture every 8 frames whose leading pictures
# are RASL, three references, weighted prediction on a fade in.
hevc hevc-open-gop-176x144 -frames:v 20 -vf fade=in:0:20 -c:v libx265 -x265-params \
  "$x265:bframes=3:b-pyramid=1:keyint=8:min-keyint=8:scenecut=0:open-gop=1:weightp=1:weightb=1:ref=3"
# Three slices a picture with wavefront entry points, 16x16 coding tree blocks, deblocking
# offsets, sign hiding and transform skipping.
hevc hevc-slices-176x144 -frames:v 6 -c:v libx265 -x265-params \
  "$x265:ctu=16:min-cu-size=8:slices=3:wpp=1:bframes=2:deblock=-2,1:signhide=1:tskip=1"
# Main 10 with the default scaling lists, chroma QP offsets, lossless coding units, constrained
# intra prediction, closed GOPs (IDR pictures with RADL pictures) and no SAO.
hevc hevc-main10-176x144 -frames:v 10 -pix_fmt yuv420p10le -c:v libx265 -x265-params \
  "$x265:scaling-list=default:cbqpoffs=2:crqpoffs=-3:cu-lossless=1:constrained-intra=1:keyint=6:min-keyint=6:open-gop=0:radl=2:bframes=2:sao=0"
# A B-pyramid of seven B-frames with four references and an IDR picture halfway.
hevc hevc-pyramid-176x144 -frames:v 24 -c:v libx265 -x265-params \
  "$x265:bframes=7:b-pyramid=1:ref=4:keyint=12:min-keyint=12:scenecut=0:open-gop=0:b-adapt=0"
# Scaling lists of x265's own, each counted up from a start in raster order, as
# pieria-headers' tests/files/hevc/make.sh makes them.
scaling_lists() {
  for size in 4X4 8X8 16X16 32X32; do
    n=8
    [ $size = 4X4 ] && n=4
    for kind in INTRA INTER; do
      for comp in LUMA CHROMAU CHROMAV; do
        [ $size = 32X32 ] && [ $comp != LUMA ] && continue
        start=$((${#kind} + ${#size} * 3 + ${#comp}))
        [ $comp = CHROMAV ] && start=$((${#kind} + ${#size} * 3 + 7))
        [ $kind = INTER ] && start=$((start + 1))
        echo "${kind}${size}_${comp} ="
        awk -v n=$n -v s=$start 'BEGIN { for (r = 0; r < n; r++) { line = ""
          for (c = 0; c < n; c++) line = line (c ? "," : "") (s + r * n + c); print line } }'
        if [ $size = 16X16 ] || [ $size = 32X32 ]; then
          echo "${kind}${size}_${comp}_DC ="
          echo $((start + 3))
        fi
      done
    done
  done
}
lists=$(mktemp -d)
scaling_lists > "$lists/lists.txt"
hevc hevc-scaling-176x144 -frames:v 4 -c:v libx265 -x265-params "$x265:scaling-list=$lists/lists.txt"
rm -r "$lists"
# hevc-open-gop-176x144 from its first CRA picture on, as a random access starts: its RASL
# pictures refer to pictures before it, so they aren't decoded or put out.
cra=$(ffprobe -v error -show_entries packet=pos,flags -of csv=p=0 hevc-open-gop-176x144.h265 |
  awk -F, '$2 ~ /K/ { n++ } n == 2 { print $1; exit }')
tail -c +$((cra + 1)) hevc-open-gop-176x144.h265 > hevc-cut-176x144.h265
# A long open GOP in Main 10 (a CRA picture every 80 frames, its parameter sets repeated) without
# its first picture, as a stream cut mid-GOP is: 79 pictures before the first IRAP picture, then
# the CRA picture's RASL pictures, are skipped. Dolby Vision profile 5's tests give it RPUs.
hevc hevc-long-gop-176x144 -frames:v 96 -pix_fmt yuv420p10le -c:v libx265 -crf 45 -x265-params \
  "$x265:keyint=80:min-keyint=80:scenecut=0:open-gop=1:bframes=3:repeat-headers=1"
second=$(ffprobe -v error -show_entries packet=pos -of csv=p=0 hevc-long-gop-176x144.h265 |
  sed -n 2p)
tail -c +$((second + 1)) hevc-long-gop-176x144.h265 > hevc-late-cra-176x144.h265
rm hevc-long-gop-176x144.h265

for name in hevc-open-gop-176x144 hevc-slices-176x144 hevc-scaling-176x144 \
  hevc-pyramid-176x144 hevc-cut-176x144; do
  ffmpeg -hide_banner -loglevel error -i "$name.h265" -fps_mode passthrough -pix_fmt nv12 \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
ffmpeg -hide_banner -loglevel error -i hevc-main10-176x144.h265 -fps_mode passthrough \
  -pix_fmt p010le -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' \
  > hevc-main10-176x144.crc

# The AV1 streams the decoder's GPU test uses, made by libsvtav1 through ffmpeg the same way, in
# the low overhead bitstream format, at sizes NVIDIA's driver decodes AV1 at (128x128 and up):
# hierarchical prediction naming up to seven references, with frames decoded but not shown and
# shown later by show_existing_frame, CDEF and loop restoration; the same cut at its second key
# frame; 10-bit film grain; superres; and four tiles. NAME.crc holds the CRC-32 of each frame
# ffmpeg's libdav1d decoder puts out, as NV12 or, at 10 bits, P010, without film grain, as the GPU
# path puts frames out.
av1() {
  name=$1
  size=$2
  frames=$3
  params=$4
  shift 4
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=24" -frames:v "$frames" "$@" \
    -c:v libsvtav1 -preset 8 -svtav1-params "crf=50:$params" -f obu "$name.obu" 2>&1 |
    grep -v '^Svt\[' || true
}
av1 av1-access-256x144 256x144 16 keyint=8:enable-restoration=1
key=$(ffprobe -v error -show_entries packet=pos,flags -of csv=p=0 av1-access-256x144.obu |
  awk -F, '$2 ~ /K/ { n++ } n == 2 { print $1; exit }')
tail -c +$((key + 1)) av1-access-256x144.obu > av1-cut-256x144.obu
av1 av1-grain10-256x144 256x144 8 keyint=8:film-grain=15 -vf noise=alls=12:allf=t -pix_fmt yuv420p10le
av1 av1-superres-256x144 256x144 8 keyint=8:superres-mode=1:superres-denom=12:superres-kf-denom=10
av1 av1-tiles-512x256 512x256 6 keyint=6:tile-columns=1:tile-rows=1
for name in av1-access-256x144 av1-cut-256x144 av1-superres-256x144 av1-tiles-512x256; do
  ffmpeg -hide_banner -loglevel error -c:v libdav1d -i "$name.obu" -fps_mode passthrough \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
ffmpeg -hide_banner -loglevel error -c:v libdav1d -export_side_data film_grain \
  -i av1-grain10-256x144.obu -fps_mode passthrough -pix_fmt p010le -f framehash -hash crc32 - |
  awk -F', *' '!/^#/ { print $NF }' > av1-grain10-256x144.crc

# The VP9 streams the decoder's GPU test uses, made by libvpx-vp9 through ffmpeg the same way, in
# IVF, at sizes NVIDIA's NVDEC decodes VP9 at (128x128 and up): two passes, with hidden
# alternate reference frames in superframes, compound prediction and frame contexts adapted
# after each frame (`-frame-parallel 0`), at 8 bits and as profile 2 at 10 bits; segmentation;
# error resilient frames; two tile columns; four tile rows (which libvpx codes only with one
# column); and an odd size. NAME.crc holds the CRC-32 of each frame ffmpeg's own VP9 decoder
# puts out, as NV12 or, at 10 bits, P010.
# OUTPUT SIZE FRAMES OPTIONS...
vp9() {
  out=$1
  size=$2
  frames=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=$size:rate=24" -frames:v "$frames" -c:v libvpx-vp9 \
    "$@" -f ivf "$out"
}
# NAME SIZE FRAMES OPTIONS..., in two passes.
vp9_two() {
  name=$1
  shift
  for pass in 1 2; do
    out=/dev/null
    [ "$pass" = 2 ] && out="$name.ivf"
    vp9 "$out" "$@" -deadline good -cpu-used 4 -auto-alt-ref 1 -lag-in-frames 16 \
      -frame-parallel 0 -pass "$pass" -passlogfile "$name"
  done
  rm -f "$name"-*.log
}
fast='-deadline realtime -cpu-used 8 -b:v 60k'
vp9_two vp9-altref-256x144 256x144 24 -pix_fmt yuv420p -b:v 100k
vp9_two vp9-ten-bit-256x144 256x144 12 -pix_fmt yuv420p10le -b:v 60k
# shellcheck disable=SC2086
vp9 vp9-segments-256x144.ivf 256x144 8 -pix_fmt yuv420p $fast -aq-mode 1
# shellcheck disable=SC2086
vp9 vp9-resilient-256x144.ivf 256x144 8 -pix_fmt yuv420p $fast -error-resilient 1
# shellcheck disable=SC2086
vp9 vp9-tiles-512x256.ivf 512x256 3 -pix_fmt yuv420p $fast -tile-columns 1
vp9 vp9-tile-rows-256x256.ivf 256x256 2 -pix_fmt yuv420p -deadline good -cpu-used 4 -b:v 100k \
  -tile-columns 0 -tile-rows 2
# shellcheck disable=SC2086
vp9 vp9-odd-201x145.ivf 202x146 6 -pix_fmt yuv420p $fast -vf crop=201:145:0:0:exact=1
for name in vp9-altref-256x144 vp9-segments-256x144 vp9-resilient-256x144 vp9-tiles-512x256 \
  vp9-tile-rows-256x256 vp9-odd-201x145; do
  ffmpeg -hide_banner -loglevel error -c:v vp9 -i "$name.ivf" -fps_mode passthrough \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done
ffmpeg -hide_banner -loglevel error -c:v vp9 -i vp9-ten-bit-256x144.ivf -fps_mode passthrough \
  -pix_fmt p010le -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' \
  > vp9-ten-bit-256x144.crc

# The burn-in references: burn.ass drawn by ffmpeg's `subtitles` filter (libass), run as a
# black box, on a 640x360 4:2:0 picture whose samples are a formula (geq truncates each to its
# code value, so the tests make the same picture), tagged BT.709 narrow range, which burn.ass's
# `YCbCr Matrix: None` has libass convert its colours with. Half a second into each second,
# each picture's planes are stacked into one grey PNG: Y on top, Cb and Cr side by side below
# (burn-NN.png). The fonts are pieria-ass's. This needs an ffmpeg built with libass, named by
# FFMPEG if it isn't `ffmpeg`; the pictures were made with ffmpeg 8.1.3 and libass 0.17.5.
picture="geq=lum='32+X*176/640+Y*16/360':cb='128+(X-160)/8':cr='128+(Y-90)/4'"
${FFMPEG:-ffmpeg} -hide_banner -loglevel error -y \
  -f lavfi -i "color=black:size=640x360:rate=2:duration=3,format=yuv420p,$picture" \
  -vf "setparams=colorspace=bt709:range=tv,subtitles=burn.ass:fontsdir=../../../pieria-ass/tests/files/fonts,select=mod(n\,2),extractplanes=y+u+v[y][u][v];[u][v]hstack[c];[y][c]vstack,format=gray" \
  -fps_mode passthrough -pred mixed -start_number 0 burn-%02d.png

# The colours references: colours.ass (solid orange text) with each `YCbCr Matrix` setting
# (left out, TV.601, PC.601, TV.709, PC.709, None) drawn the same way on a flat 320x180 picture
# tagged BT.709 narrow range (colours-NAME.png).
flat="geq=lum=100:cb=110:cr=150"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for matrix in missing TV.601 PC.601 TV.709 PC.709 None; do
  if [ "$matrix" = missing ]; then
    cp colours.ass "$work/colours.ass"
  else
    sed "s/^ScriptType: v4.00+/&\nYCbCr Matrix: $matrix/" colours.ass > "$work/colours.ass"
  fi
  ${FFMPEG:-ffmpeg} -hide_banner -loglevel error -y \
    -f lavfi -i "color=black:size=320x180:rate=1:duration=1,format=yuv420p,$flat" \
    -vf "setparams=colorspace=bt709:range=tv,subtitles=$work/colours.ass:fontsdir=../../../pieria-ass/tests/files/fonts,extractplanes=y+u+v[y][u][v];[u][v]hstack[c];[y][c]vstack,format=gray" \
    -frames:v 1 "colours-$matrix.png"
done

# The AV1 stream the checks on the Vulkan AV1 encoder's output are tested on: a key frame then
# an inter frame, each shown as it's decoded (SVT-AV1's low delay), twice, as the encoder writes
# two segments of two pictures.
ffmpeg -hide_banner -loglevel error -y -bitexact -f lavfi -i testsrc2=size=64x64:rate=30 \
  -frames:v 4 -pix_fmt yuv420p -c:v libsvtav1 -preset 12 -crf 60 -g 2 \
  -svtav1-params pred-struct=1:enable-tf=0 -f obu av1-ipp-8-64x64.obu 2>&1 |
  grep -v '^Svt' || true
