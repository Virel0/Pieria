#!/bin/sh
# Makes the test files in this folder: what ffmpeg's HLS muxer writes, as a black box, with the
# options the copy-to-HLS job uses for fMP4 segments, from three quarters of a second of generated picture and
# tone in Matroska. Each file is the init segment followed by every chunk, in order; each chunk
# starts with its styp box. Run it from this folder; the files are committed, so this is only
# needed to change them.
set -eu

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

picture='testsrc2=size=64x48:rate=24:duration=0.75'
tone='sine=frequency=440:sample_rate=48000:duration=0.75'
quiet='-hide_banner -loglevel error -y -bitexact'
# A key frame every quarter of a second, and B-frames, so chunks hold composition offsets. With
# key frames closer together, the first chunk of the AC-3 files comes before any audio, and
# ffmpeg writes an init segment it can't read back.
hevc='-c:v libx265 -preset ultrafast -crf 40 -x265-params log-level=error:keyint=6:min-keyint=6:bframes=3:info=0'

# The copy-to-HLS job's options: the file's own times moved on by 10 s, a chunk per key frame,
# no edit list and no segment index.
hls() {
  out="$work/hls"
  rm -rf "$out"
  mkdir "$out"
  # shellcheck disable=SC2086
  ffmpeg -hide_banner -nostdin -v error -y -copyts -i "$1" -map 0:v:0 $3 -sn -dn \
    -c:v copy $2 -c:a copy -avoid_negative_ts disabled \
    -hls_segment_options avoid_negative_ts=disabled:use_editlist=0:movflags=+skip_sidx+frag_discont \
    -f hls -hls_time 0.001 -hls_list_size 0 -hls_segment_type fmp4 \
    -hls_fmp4_init_filename init.mp4 -start_number 0 -output_ts_offset 10.000 \
    -hls_segment_filename "$out/c%d.m4s" "$out/x.m3u8"
  cat "$out/init.mp4" > "$4"
  i=0
  while [ -f "$out/c$i.m4s" ]; do
    cat "$out/c$i.m4s" >> "$4"
    i=$((i + 1))
  done
}

# HEVC with each audio codec the job copies.
for audio in 'aac -b:a 32k' 'ac3 -b:a 96k' 'eac3 -b:a 96k' flac libopus 'alac' 'libmp3lame -b:a 32k'; do
  name=$(echo "$audio" | cut -d' ' -f1 | sed 's/^lib//; s/mp3lame/mp3/')
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $hevc -c:a $audio "$work/src.mkv"
  hls "$work/src.mkv" '-tag:v hvc1' '-map 0:a:0' "hevc-$name.mp4"
  # The audio's first frames in Matroska too, for codecs whose setup Matroska keeps in another
  # form than MP4: its codec private data is the source's.
  case $name in aac | flac | opus | alac)
    # shellcheck disable=SC2086
    ffmpeg $quiet -i "$work/src.mkv" -map 0:a -c copy -t 0.05 "audio-$name.mkv" ;;
  esac
done

# H.264 with AAC.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx264 -preset ultrafast -crf 40 -g 6 -bf 2 -c:a aac -b:a 32k "$work/src.mkv"
hls "$work/src.mkv" '-tag:v avc1' '-map 0:a:0' h264-aac.mp4

# Dolby Vision 8.4, from pieria-headers' test file, tagged dvh1 as the job does.
hls ../../../pieria-headers/tests/files/dv-hevc.mkv '-tag:v dvh1 -strict unofficial' '' hevc-dolby-vision.mp4
