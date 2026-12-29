#!/bin/sh
# Makes the ASF files the tests read, with ffmpeg's ASF writer run as a black box: test pictures
# and tones, about a second or less, nothing from a real library. One is then cut short, and
# rewrite.py lays some out otherwise. Beside them, what ffprobe says of each: expected.txt lists every packet (its stream, its decode time in
# milliseconds, its size, the place of the data packet it starts in and whether it's a keyframe),
# expected-shown.txt when its decoder shows each H.264 keyframe, and expected-probe.txt the file
# and its streams. Run it from this folder; the files are committed, so this is only needed to
# change them.
set -eu

quiet='-hide_banner -loglevel error -y'
exact='-fflags +bitexact -flags +bitexact'
copies=../../../pieria-probe/tests/files

# make NAME VIDEO-SOURCE AUDIO-SOURCE [FFMPEG OPTIONS...]
make() {
  name=$1 video=$2 audio=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$video" -f lavfi -i "$audio" "$@" $exact -f asf "$name"
}

make h264-aac.wmv testsrc2=size=64x48:rate=25:duration=0.8 sine=frequency=440:sample_rate=48000:duration=0.8 \
  -c:v libx264 -bf 2 -g 8 -pix_fmt yuv420p -c:a aac -ac 2 -b:a 48k -metadata:s:a:0 language=fre
# The same H.264 copied from MP4, which keeps its avcC record and lengths.
make copied.mp4 testsrc2=size=64x48:rate=25:duration=0.48 sine=duration=0.1 \
  -map 0 -c:v libx264 -bf 2 -g 6 -pix_fmt yuv420p -f mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i copied.mp4 -c copy $exact h264-from-mp4.wmv
rm copied.mp4

# Chapters, tags, pixels that aren't square, an index of two entries or more past the preroll, and
# frames in several of the small packets.
cat > chapters.txt <<'TXT'
;FFMETADATA1
title=Test pictures
artist=Someone
album=An album
track=3
genre=Test
composer=Someone else
copyright=Nobody
comment=Made for a test
custom=As it is
[CHAPTER]
TIMEBASE=1/1000
START=0
END=500
title=One
[CHAPTER]
TIMEBASE=1/1000
START=500
END=1200
title=Zweites Stück
TXT
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=24000/1001:duration=1.2 \
  -f lavfi -i sine=frequency=440:sample_rate=44100:duration=1.2 -i chapters.txt \
  -map 0 -map 1 -map_metadata 2 -map_chapters 2 -vf setsar=4/3 -c:v wmv2 -g 12 -b:v 100k \
  -c:a wmav2 -b:a 32k -packet_size 500 $exact wmv2-wmav2.wmv
rm chapters.txt

# Two languages, and several frames to a packet.
make wmv1-mp3-ac3.wmv testsrc2=size=64x48:rate=30000/1001:duration=0.5 sine=frequency=440:sample_rate=48000:duration=0.5 \
  -map 0 -map 1 -map 1 -c:v wmv1 -g 10 -b:v 60k -c:a:0 libmp3lame -b:a:0 32k -c:a:1 ac3 -b:a:1 64k \
  -metadata:s:a:0 language=eng -metadata:s:a:1 language=ger
make mjpeg-pcm.wmv testsrc2=size=32x24:rate=5:duration=0.6 sine=frequency=440:sample_rate=8000:duration=0.6 \
  -c:v mjpeg -c:a pcm_s16le -packet_size 700
make msmpeg4-wmav1.wmv testsrc2=size=64x48:rate=15:duration=0.4 sine=frequency=440:sample_rate=22050:duration=0.4 \
  -c:v msmpeg4 -b:v 60k -c:a wmav1 -b:a 32k
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i sine=frequency=440:sample_rate=44100:duration=0.6 -c:a libmp3lame -b:a 32k \
  -metadata title=Tone $exact mp3.wma

# VC-1 whose headers were written by hand, copied in: a STRUCT_C, and a sequence header.
# shellcheck disable=SC2086
ffmpeg $quiet -i $copies/vc1-main.mkv -map 0:v -c copy -map_metadata -1 $exact vc1-main.wmv
# shellcheck disable=SC2086
ffmpeg $quiet -i $copies/vc1-advanced.mkv -map 0:v -c copy -map_metadata -1 $exact vc1-advanced.wmv

# Written to a pipe, where the writer can't go back to fill in sizes and times.
# shellcheck disable=SC2086
ffmpeg $quiet -i msmpeg4-wmav1.wmv -c copy $exact -f asf - | cat > pipe.wmv

# Cut short in the middle of a packet.
python3 - <<'PY'
data = open('wmv1-mp3-ac3.wmv', 'rb').read()
open('truncated.wmv', 'wb').write(data[:len(data) * 3 // 5])
PY

# Some of them again, laid out as ffmpeg doesn't.
python3 rewrite.py

: > expected.txt
: > expected-shown.txt
: > expected-probe.txt
for f in h264-aac.wmv h264-from-mp4.wmv wmv2-wmav2.wmv wmv1-mp3-ac3.wmv mjpeg-pcm.wmv \
  msmpeg4-wmav1.wmv mp3.wma vc1-main.wmv vc1-advanced.wmv pipe.wmv truncated.wmv \
  objects.wmv widths.wmv alone.wmv several.wma spread.wma; do
  echo "file $f" >> expected.txt
  ffprobe -v error -show_entries packet=stream_index,dts,size,pos,flags -of csv=p=0 "$f" |
    awk -F, '{ print $1, $2, $3, $4, ($5 ~ /K/) ? "K" : "-" }' >> expected.txt
  {
    echo "file $f"
    ffprobe -v error -show_entries format=format_name,start_time,duration,bit_rate -of default=nw=1 "$f"
    ffprobe -v error -show_entries stream=index,codec_name,width,height,sample_aspect_ratio,r_frame_rate,avg_frame_rate,sample_rate,channels,duration,bit_rate \
      -of compact=p=0:nk=0 "$f"
  } >> expected-probe.txt
done
for f in h264-aac.wmv h264-from-mp4.wmv wmv2-wmav2.wmv wmv1-mp3-ac3.wmv; do
  printf '%s' "$f" >> expected-shown.txt
  ffprobe -v error -select_streams v -show_entries frame=key_frame,best_effort_timestamp -of csv=p=0 "$f" |
    awk -F, '$1 == 1 { printf " %s", $2 }' >> expected-shown.txt
  echo >> expected-shown.txt
done
