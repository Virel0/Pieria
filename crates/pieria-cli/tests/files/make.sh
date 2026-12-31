#!/bin/sh
# Makes the files `gpu-decode`'s tests of video read from Matroska, WebM and MP4 files use, with
# ffmpeg run as a black box. Run it from this folder; the files are committed, so this is only
# needed to change them.
#
# Each video is stored three ways: in Matroska (or WebM), copied into MP4, and as its elementary
# stream, so decoding it from a file can be checked against decoding the stream alone. NAME.crc
# holds the CRC-32 of each picture ffmpeg's decoder puts out from the elementary stream, as NV12
# (P010 at 10 bits), in output order.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
source='testsrc2=size=176x144:rate=24'
crc() {
  ffmpeg -hide_banner -loglevel error -i "$1" -fps_mode passthrough -pix_fmt "${2:-nv12}" \
    -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "${1%.*}.crc"
}

# H.264 by libx264 from ffmpeg's testsrc2 at 24 fps: a B-pyramid of three B-frames with four
# references, an IDR picture every 12 frames, SEI units dropped. Matroska stores it in
# milliseconds, MP4 in its own ticks with composition offsets and an edit list.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 24 -c:v libx264 -profile:v high -bf 3 -g 12 \
  -x264-params b-pyramid=normal:ref=4 -bsf:v filter_units=remove_types=6 h264-pyramid-176x144.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-pyramid-176x144.mkv -c copy h264-pyramid-176x144.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-pyramid-176x144.mkv -c copy -bsf:v h264_mp4toannexb -f h264 \
  h264-pyramid-176x144.h264
crc h264-pyramid-176x144.h264

# H.264 at 30 frames a second, and 5 from the keyframe at 1 s on.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=30 \
  -vf 'select=lt(n\,30)+not(mod(n\,6)),format=yuv420p' -fps_mode vfr -t 2.6 -c:v libx264 \
  -preset veryslow -crf 30 -bf 0 -force_key_frames 1 -bsf:v filter_units=remove_types=6 \
  h264-uneven-64x48.mkv

# H.265 by libx265 the same way as the first: B-pyramids of three B-frames, a CRA picture every 8 frames
# whose leading pictures are RASL, SEI units dropped.
x265='info=0:log-level=error'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 24 -c:v libx265 -x265-params \
  "$x265:bframes=3:b-pyramid=1:keyint=8:min-keyint=8:scenecut=0:open-gop=1:ref=3" \
  -bsf:v 'filter_units=remove_types=39|40' hevc-open-gop-176x144.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-open-gop-176x144.mkv -c copy -tag:v hvc1 hevc-open-gop-176x144.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-open-gop-176x144.mkv -c copy -bsf:v hevc_mp4toannexb -f hevc \
  hevc-open-gop-176x144.h265
crc hevc-open-gop-176x144.h265

# The same at 10 bits (Main 10), half as long.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -frames:v 12 -pix_fmt yuv420p10le -c:v libx265 -x265-params \
  "$x265:bframes=3:b-pyramid=1:keyint=8:min-keyint=8:scenecut=0:open-gop=1:ref=3:crf=34" \
  -bsf:v 'filter_units=remove_types=39|40' hevc-main10-176x144.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-main10-176x144.mkv -c copy -tag:v hvc1 hevc-main10-176x144.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-main10-176x144.mkv -c copy -bsf:v hevc_mp4toannexb -f hevc \
  hevc-main10-176x144.h265
crc hevc-main10-176x144.h265 p010le

# The same at 10 bits as HDR10 with its light, and as HLG.
for hdr in \
  'pq smpte2084:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50):max-cll=600,200' \
  'hlg arib-std-b67'; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i testsrc2=size=128x96:rate=24 -frames:v 8 -pix_fmt yuv420p10le \
    -c:v libx265 -x265-params \
    "$x265:keyint=4:scenecut=0:colorprim=bt2020:colormatrix=bt2020nc:transfer=${hdr#* }" \
    "hevc-${hdr%% *}-128x96.mkv"
done

# H.265 of one small picture in each format neither the GPU path nor the processor's decoder
# takes: 4:2:2, 4:4:4, monochrome and 12 bits.
for format in yuv422p yuv444p gray yuv420p12le; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i testsrc2=size=64x64:rate=24 -frames:v 1 -pix_fmt $format \
    -c:v libx265 -x265-params "$x265:crf=40" -bsf:v 'filter_units=remove_types=39|40' -f hevc \
    hevc-refused-$format-64x64.h265
done

# AV1: pieria-gpu's av1-access-256x144.obu (its CRCs are there too) in WebM and MP4.
gpu=../../../pieria-gpu/tests/files
# shellcheck disable=SC2086
ffmpeg $quiet -i "$gpu/av1-access-256x144.obu" -c copy av1-access-256x144.webm
# shellcheck disable=SC2086
ffmpeg $quiet -i "$gpu/av1-access-256x144.obu" -c copy av1-access-256x144.mp4
# AV1 at 10 bits with film grain, a key frame every 8 frames and hidden frames shown later. Its
# CRCs are of the frames without the grain, as Pieria puts them out.
# shellcheck disable=SC2086
SVT_LOG=1 ffmpeg $quiet -f lavfi -i "$source" -frames:v 12 -pix_fmt yuv420p10le -c:v libsvtav1 \
  -preset 8 -svtav1-params crf=50:keyint=8:scm=0:film-grain=20:lp=1 av1-grain10-176x144.webm
# shellcheck disable=SC2086
ffmpeg $quiet -i av1-grain10-176x144.webm -c copy av1-grain10-176x144.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i av1-grain10-176x144.webm -c copy -f obu av1-grain10-176x144.obu
ffmpeg -hide_banner -loglevel error -c:v libdav1d -export_side_data film_grain \
  -i av1-grain10-176x144.obu -fps_mode passthrough -pix_fmt p010le -f framehash -hash crc32 - |
  awk -F', *' '!/^#/ { print $NF }' > av1-grain10-176x144.crc

# VP9: pieria-gpu's vp9-altref-256x144.ivf (its CRCs are there too), with hidden frames in
# superframes, in WebM and MP4; and pieria-headers' 4:4:4 and 12-bit streams in WebM, which the
# GPU path refuses.
# shellcheck disable=SC2086
ffmpeg $quiet -i "$gpu/vp9-altref-256x144.ivf" -c copy vp9-altref-256x144.webm
# shellcheck disable=SC2086
ffmpeg $quiet -i "$gpu/vp9-altref-256x144.ivf" -c copy vp9-altref-256x144.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i "$gpu/vp9-ten-bit-256x144.ivf" -c copy vp9-ten-bit-256x144.webm
headers=../../../pieria-headers/tests/files/vp9
for name in four-four-four twelve-bit; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "$headers/$name.ivf" -c copy "vp9-$name.webm"
done

# VP9 whose frame headers signal colour, and whose WebM Colour element says the rest: 8-bit
# BT.709 at full range, and 10-bit BT.2020 with PQ at studio range. The colour is set on the
# frames, which ffmpeg's encoder and muxer take it from.
vp9_colour() {
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "testsrc2=size=256x144:rate=24" -frames:v 4 -vf "setparams=$2,format=$3" \
    -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 200k "$1"
}
vp9_colour vp9-bt709-full-256x144.webm \
  range=pc:colorspace=bt709:color_primaries=bt709:color_trc=bt709 yuv420p
vp9_colour vp9-pq-256x144.webm \
  range=tv:colorspace=bt2020nc:color_primaries=bt2020:color_trc=smpte2084 yuv420p10le
# The BT.709 full-range stream copied into MP4 with its colour unspecified, so the file has no
# `colr` and only the frame headers say BT.709 at full range.
# shellcheck disable=SC2086
ffmpeg $quiet -i vp9-bt709-full-256x144.webm -c copy -colorspace unspecified \
  -color_primaries unspecified -color_trc unspecified vp9-bt709-full-256x144.mp4
# 10-bit BT.2020 PQ with HDR10's static metadata in the WebM Colour element: a mastering
# display of 0.005 to 1000 cd/m2 with P3-D65 primaries (MasteringMetadata), MaxCLL 400 and
# MaxFALL 100, which ffmpeg's options give the input and its muxer writes. The pictures' codes are
# scaled to 0.65 of their range about black and grey, so the brightest, read as PQ, is near
# 390 cd/m2: within what the metadata says, and dim enough that tone mapping from a 400 cd/m2
# white differs from the 1000 cd/m2 assumed without it.
# shellcheck disable=SC2086
ffmpeg $quiet \
  -mastering_display "G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50)" \
  -content_light 400,100 -f lavfi -i "testsrc2=size=256x144:rate=24" -frames:v 4 \
  -vf "lutyuv=y=16+(val-16)*0.65:u=128+(val-128)*0.65:v=128+(val-128)*0.65,\
setparams=range=tv:colorspace=bt2020nc:color_primaries=bt2020:color_trc=smpte2084,\
format=yuv420p10le" \
  -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 200k vp9-pq-mastering-256x144.webm
# That file, the BT.709 full-range one and the 4:4:4 one copied into MP4, whose sample
# descriptions say it in `vpcC`, `colr`, `mdcv` and `clli` (docs/observations/vp9-in-mp4.md).
for name in pq-mastering-256x144 four-four-four; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "vp9-$name.webm" -c copy "vp9-$name.mp4"
done
# shellcheck disable=SC2086
ffmpeg $quiet -i vp9-bt709-full-256x144.webm -c copy vp9-bt709-full-colr-256x144.mp4

# Audio that starts 0.1 s after the video, for checking the two line up: H.264 with B-frames
# (an edit list in MP4) and AAC delayed by -itsoffset, which ffmpeg's MP4 muxer writes as an
# empty edit before the audio's own and Matroska as blocks from 100 ms. ffprobe gives the video
# a start of 0 and the audio 0.1 s in both.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$source" -itsoffset 0.1 -f lavfi -i sine=frequency=440:sample_rate=48000 \
  -t 1 -map 0 -map 1 -c:v libx264 -profile:v high -bf 2 -g 24 -c:a aac -b:a 64k \
  -shortest av-late-audio-176x144.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i av-late-audio-176x144.mp4 -c copy av-late-audio-176x144.mkv

# Sound only from 1.2 to 2.3 s of a four-second picture with a keyframe every second: TrueHD
# mono, for host AAC's silence before a track's sound starts and after it ends.
for kind in mp4 mkv; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=24:duration=4 -itsoffset 1.2 -f lavfi \
    -i sine=frequency=440:sample_rate=48000:duration=1.1 -map 0 -map 1 -c:v libx264 \
    -profile:v high -bf 2 -g 24 -sc_threshold 0 -crf 45 -c:a truehd -strict -2 \
    sound-inside-64x48.$kind
done

# `level`'s trailer: two seconds of H.264 (B-frames, so composition offsets and an edit list)
# and of AAC stereo at 48 kHz, a tone at -20 dBFS with a louder burst, in MP4 as ffmpeg writes
# one with its index first.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=64x48:rate=24:duration=2" -f lavfi \
  -i "aevalsrc=0.1*sin(2*PI*440*t)+if(between(t\,1\,1.01)\,0.8*sin(2*PI*3000*t)\,0)|0.1*sin(2*PI*550*t):s=48000:d=2" \
  -c:v libx264 -bf 2 -g 12 -c:a aac -b:a 64k -movflags +faststart level.mp4
# The same with its sound half a second late: an empty edit before the sound track's own.
# shellcheck disable=SC2086
ffmpeg $quiet -i level.mp4 -itsoffset 0.5 -i level.mp4 -map 0:v -map 1:a -c copy \
  -movflags +faststart level-late.mp4

# The H.264 and H.265 streams above in transport streams, as ffmpeg muxes them (a picture to a
# PES packet, its clock from 1.4 s): H.264 beside a second of AAC that starts 0.1 s after it, and
# alone as a Blu-ray's M2TS, each packet after a 4-byte arrival time. Then in AVI, which stores
# no presentation times: H.264 beside a second of AC-3.
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-pyramid-176x144.mkv -itsoffset 0.1 -f lavfi \
  -i sine=frequency=440:sample_rate=48000 -t 1 -map 0 -map 1 -c:v copy -c:a aac -b:a 64k \
  -f mpegts h264-pyramid-176x144.ts
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-pyramid-176x144.mkv -c copy -f mpegts -mpegts_m2ts_mode 1 \
  h264-pyramid-176x144.m2ts
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-open-gop-176x144.mkv -c copy -f mpegts hevc-open-gop-176x144.ts
# shellcheck disable=SC2086
ffmpeg $quiet -framerate 24 -i h264-pyramid-176x144.h264 -f lavfi \
  -i sine=frequency=440:sample_rate=48000 -t 1 -map 0 -map 1 -c:v copy -c:a ac3 -b:a 64k \
  h264-pyramid-176x144.avi
# shellcheck disable=SC2086
ffmpeg $quiet -framerate 24 -i hevc-open-gop-176x144.h265 -c copy -tag:v HEVC \
  hevc-open-gop-176x144.avi

# MPEG-2 with two B-pictures between references and open groups of eight, in Matroska and in a
# transport stream; interlaced, coded as fields within frames; and in 4:2:2. The CRC-32s are
# from ffmpeg's floating-point inverse DCT (`-idct faani`), the closest to Annex A's exact one.
mpeg2() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$source" -frames:v 24 -c:v mpeg2video -g 8 -bf 2 -q:v 8 "$@" \
    "$name-176x144.mkv"
  ffmpeg -hide_banner -loglevel error -idct faani -i "$name-176x144.mkv" -fps_mode passthrough \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' \
    > "$name-176x144.crc"
}
mpeg2 mpeg2-open-gop
mpeg2 mpeg2-interlaced -vf setfield=tff -flags +ilme+ildct
mpeg2 mpeg2-422 -pix_fmt yuv422p
rm mpeg2-422-176x144.crc
# shellcheck disable=SC2086
ffmpeg $quiet -i mpeg2-open-gop-176x144.mkv -c copy -f mpegts mpeg2-open-gop-176x144.ts
# And in a program stream.
# shellcheck disable=SC2086
ffmpeg $quiet -i mpeg2-open-gop-176x144.mkv -c copy -f vob mpeg2-open-gop-176x144.vob

# And MPEG-1's, of pieria-ts's file, as mpeg2 gives the others.
ffmpeg -hide_banner -loglevel error -idct faani -i ../../../pieria-ts/tests/files/mpeg1-video.mpg \
  -map 0:v -fps_mode passthrough -pix_fmt nv12 -f framehash -hash crc32 - \
  | awk -F', *' '!/^#/ { print $NF }' > mpeg1-video.crc

# MPEG-2 coded as field pictures, which ffmpeg's encoder can't make: pieria-mpeg2's test stream,
# whose DC-only blocks give every inverse DCT the same samples. A Matroska block and a transport
# stream's PES packet hold both fields of a frame; split_fields.py gives each field its own packet.
for kind in mkv ts; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -fflags +genpts -r 25 -i ../../../pieria-mpeg2/tests/files/fields.m2v -c copy \
    "mpeg2-fields-96x64.$kind"
done
python3 split_fields.py mpeg2-fields-96x64.ts mpeg2-field-packets-96x64.ts timed
python3 split_fields.py mpeg2-fields-96x64.ts mpeg2-untimed-fields-96x64.ts untimed
crc mpeg2-fields-96x64.mkv
# And that crate's stream of an odd size, which ffmpeg's encoder doesn't make either.
# shellcheck disable=SC2086
ffmpeg $quiet -fflags +genpts -r 25 -i ../../../pieria-mpeg2/tests/files/odd-49x37.m2v -c copy \
  mpeg2-odd-49x37.mkv

# MPEG-4 Part 2 with two B-frames between references, as AVI stores it (no times, the first keyframe
# holding the headers), packed as DivX packs it, with frames dropped, in
# Matroska, as its writers name it and as files made from AVI do, and in MP4. The CRC-32s are of ffmpeg's floating-point inverse DCT, and without what it
# leaves out of weighted blocks for speed. This quantiser's DCs are whole samples, so no sample is
# half way between two, which the standard lets a decoder round either way.
mpeg4() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=25 -frames:v 24 "$@" -c:v mpeg4 -g 12 -bf 2 -q:v 4 \
    -fflags +bitexact "$name"
}
mpeg4 mpeg4-96x64.avi -vtag XVID -vf setsar=16/11
mpeg4 mpeg4-96x64.mkv
mpeg4 mpeg4-96x64.mp4
mpeg4 mpeg4-dropped-96x64.avi -vf "select='not(between(n\,7\,9))'" -fps_mode passthrough
python3 pack_mpeg4.py mpeg4-96x64.avi mpeg4-packed-96x64.avi 25
python3 vfw_mpeg4.py mpeg4-96x64.mkv mpeg4-vfw-96x64.mkv 96 64
python3 pack_mpeg4.py mpeg4-96x64.avi mpeg4-packed-empty-96x64.avi 25 empty
for name in mpeg4-96x64 mpeg4-dropped-96x64; do
  ffmpeg -hide_banner -loglevel error -idct faani -flags +bitexact -i "$name.avi" -fps_mode passthrough \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

# VP8 in WebM with frames that are never shown, which libvpx makes in a second pass, and a second key
# frame half way, beside Vorbis; and with a layer of alpha, which WebM keeps beside each frame and nothing here reads. The CRC-32s are of
# libvpx's decoder, which leaves the alpha out too.
for pass in 1 2; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=25 -f lavfi -i sine=440:sample_rate=48000:duration=1.6 \
    -frames:v 40 -c:v libvpx -g 20 -keyint_min 20 -b:v 60k -cpu-used 0 -auto-alt-ref 1 -lag-in-frames 25 \
    -pass $pass -passlogfile vp8.tmp -c:a vorbis -strict -2 -ac 2 -b:a 32k -fflags +bitexact \
    vp8-vorbis-96x64.webm
done
rm vp8.tmp-0.log
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=96x64:rate=25 -frames:v 6 \
  -vf "format=yuva420p,geq=lum='p(X\,Y)':cb='p(X\,Y)':cr='p(X\,Y)':a='4*X\-N'" \
  -c:v libvpx -b:v 60k -auto-alt-ref 0 -fflags +bitexact vp8-alpha-96x64.webm
for name in vp8-vorbis-96x64 vp8-alpha-96x64; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -c:v libvpx -i "$name.webm" -map 0:v -fps_mode passthrough -pix_fmt nv12 -f framehash -hash crc32 - |
    awk -F', *' '!/^#/ { print $NF }' > "$name.crc"
done

# Two sequences joined, with B pictures and other colour in each (matrix, transfer, range and
# where chroma sits), so the first one's last pictures wait to be put out when the second one's
# parameter sets come. The H.265 one is HDR: PQ whose SEI messages give its light, then HLG without.
mkdir -p joined
colour_change() {
  half=0
  while read -r siting said more; do
    # shellcheck disable=SC2086
    ffmpeg $quiet -nostdin -f lavfi -i testsrc2=size=96x64:rate=24 -frames:v 9 \
      -vf "trim=start_frame=$((half * 9)),setpts=N/24/TB,format=$2,setparams=$said" \
      -chroma_sample_location "$siting" -f "$1" ${more# } "joined-$half.$1"
    half=$((half + 1))
  done
  cat "joined-0.$1" "joined-1.$1" > "$3"
  rm "joined-0.$1" "joined-1.$1"
}
sdr='-c:v libx264 -profile:v high -bf 3 -x264-params b-pyramid=normal:ref=4 -bsf:v filter_units=remove_types=6'
colour_change h264 yuv420p joined/h264-colour-change-96x64.h264 <<HALVES
left colorspace=smpte170m:color_primaries=smpte170m:color_trc=smpte170m:range=tv $sdr
topleft colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=pc $sdr
HALVES
light='master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(40000000,50)'
hdr="-c:v libx265 -x265-params $x265:bframes=3:b-pyramid=1"
colour_change hevc yuv420p10le joined/hevc-colour-change-96x64.h265 <<HALVES
topleft colorspace=bt2020nc:color_primaries=bt2020:color_trc=smpte2084:range=tv $hdr:$light:max-cll=3000,400
left colorspace=bt2020nc:color_primaries=bt2020:color_trc=arib-std-b67:range=tv $hdr
HALVES

# The first two pictures of the pyramid file as ffmpeg turns them for each display matrix, as NV12:
# its matrix's rotation as ffprobe gives it, whether it mirrors, and their CRC-32s.
while read -r rotation kind options; do
  # shellcheck disable=SC2086
  sums=$(ffmpeg -hide_banner -loglevel error $options -i h264-pyramid-176x144.mp4 -frames:v 2 \
    -pix_fmt nv12 -f framehash -hash crc32 - | awk -F', *' '!/^#/ { printf " %s", $NF }')
  echo "$rotation $kind$sums"
done > turned-176x144.crcs <<'TURNS'
90 turned -display_rotation 90
-180 turned -display_rotation 180
-90 turned -display_rotation -90
-180 mirrored -display_rotation 0 -display_hflip
90 mirrored -display_rotation 90 -display_hflip
0 mirrored -display_rotation 180 -display_hflip
-90 mirrored -display_rotation -90 -display_hflip
TURNS

# Video in ASF, which stores when frames are decoded: asf.times holds when ffmpeg's decoder shows
# each picture, in milliseconds, but for the last ones, which it doesn't time.
for name in h264-pyramid-176x144.mkv mpeg4-96x64.mkv mpeg2-open-gop-176x144.mkv vp8-vorbis-96x64.webm; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "$name" -map 0:v -c copy -fflags +bitexact "${name%.*}.wmv"
  printf '%s' "${name%.*}"
  ffprobe -v error -show_entries frame=best_effort_timestamp -of csv=p=0 "${name%.*}.wmv" |
    awk -F, '$1 != "N/A" { printf " %s", $1 }'
  echo
done > asf.times
