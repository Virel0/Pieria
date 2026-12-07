#!/bin/sh
# Makes the remux test files in this folder, with ffmpeg run as a black box: four seconds of
# generated picture and tone, with a keyframe every two seconds and B-frames, so a copy has two
# segments and decode times that differ from presentation times. Run it from this folder; the
# files are committed, so this is only needed to change them.
set -eu

picture='testsrc2=size=64x48:rate=12:duration=4'
tone='sine=frequency=440:sample_rate=48000:duration=4'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264 at 12 fps with B-frames held back two frames and closed groups of pictures, with AAC, whose
# encoder delay Matroska keeps as the track's codec delay.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx264 -preset medium -crf 45 -bf 3 -g 24 \
  -c:a aac -b:a 16k -ac 1 \
  h264-bframes.mkv

# HEVC with B-frames and open groups of pictures (x265's default), with E-AC-3.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx265 -preset fast -crf 45 -x265-params log-level=error:bframes=3:keyint=24 \
  -c:a eac3 -b:a 32k -ac 1 \
  hevc-open-gop.mkv

# The same streams in MP4, which stores decode times and an edit list.
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-bframes.mkv -c copy h264-bframes.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-open-gop.mkv -c copy -tag:v hvc1 hevc-open-gop.mp4

# Dolby Vision, synthetic: a second of 10-bit HEVC, to which Pieria's RPU writer adds an RPU per
# frame (examples/dolby_vision_p7.rs): profile 7 with an enhancement layer NAL unit per frame,
# its residual able to be non-zero (fel) or always zero (mel), and profile 8.1. ffmpeg copies
# each into an ordinary MP4 file, and from that into Matroska; it keeps the Dolby Vision record
# only with -strict unofficial.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=12:duration=1' -pix_fmt yuv420p10le \
  -c:v libx265 -preset fast -crf 45 -x265-params log-level=error:bframes=2:keyint=6:info=0 \
  -tag:v hvc1 dv-base.mp4
for kind in fel mel p81; do
  cargo run -q -p pieria-remux --example dolby_vision_p7 -- dv-base.mp4 "dv-$kind.frag.mp4" "$kind"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "dv-$kind.frag.mp4" -c copy -tag:v hvc1 -strict unofficial "dv-$kind.mp4"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "dv-$kind.mp4" -c copy -strict unofficial "dv-$kind.mkv"
  rm "dv-$kind.frag.mp4"
done
rm dv-base.mp4 dv-mel.mkv dv-p81.mkv dv-fel.mp4
mv dv-fel.mkv dolby-vision-7-fel.mkv
mv dv-mel.mp4 dolby-vision-7-mel.mp4
mv dv-p81.mp4 dolby-vision-81.mp4

# Audio alone, for copies into MPEG-TS segments without video: AAC at 44.1 kHz in Matroska, in
# German, with 3 ms more between two frames at 1.2 s, so ffmpeg counts samples and starts
# again from a stored time; AAC at 48 kHz in MP4; AC-3 at 44.1 kHz (codec delay 5.8 ms) and
# MP3 at 22.05 kHz in Matroska; E-AC-3 in MP4. Then the segments ffmpeg's HLS muxer makes of
# each with Melete's copy options and no video, a second each, named NAME.N.ts, and its list,
# NAME.m3u8.
tone() { echo "sine=frequency=440:sample_rate=$1:duration=2.5"; }
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 44100)" -af 'asetpts=PTS+gte(T\,1.2)*0.003/TB' \
  -c:a aac -b:a 32k -metadata:s:a:0 language=deu audio-aac.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 48000)" -c:a aac -b:a 32k audio-aac.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 44100)" -c:a ac3 -b:a 32k audio-ac3.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 48000)" -c:a eac3 -b:a 32k audio-eac3.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 22050)" -c:a libmp3lame -b:a 32k audio-mp3.mkv
# AAC laced four frames to a block, as some muxers lace audio and ffmpeg's doesn't, written by
# laced.py from ffmpeg's ADTS: the last four frames in a BlockGroup lasting 128 ms, so they're
# placed 32 ms apart.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 48000)" -c:a aac -b:a 32k -f adts laced.aac
python3 laced.py laced.aac audio-laced.mkv 48000 4 4 128
rm laced.aac
for file in audio-aac.mkv audio-aac.mp4 audio-ac3.mkv audio-eac3.mp4 audio-mp3.mkv \
  audio-laced.mkv; do
  name=${file%.*}-${file##*.}
  mkdir hls
  ffmpeg -hide_banner -nostdin -v error -y -copyts -i "file:$file" -map 0:a:0 \
    -sn -dn -max_muxing_queue_size 2048 -c:a copy -avoid_negative_ts disabled \
    -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 1 -hls_list_size 0 \
    -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/seg%d.ts' hls/ffmpeg.m3u8
  for segment in hls/seg*.ts; do
    n=${segment#hls/seg}
    mv "$segment" "$name.${n%.ts}.ts"
  done
  mv hls/ffmpeg.m3u8 "$name.m3u8"
  rm -r hls
done

# MP3 in MP4, whose object types ffprobe names MP3: 22.05 kHz (0x69, MPEG-2 audio) alone, with
# the segments ffmpeg's HLS muxer makes of it with no video, as above; and 44.1 kHz (0x6B,
# MPEG-1 audio) beside H.264 at 24 fps, in French, with ffmpeg's chunks, one per keyframe, with
# Melete's copy options for MPEG-TS, named NAME.N.ts.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 22050)" -c:a libmp3lame -b:a 32k audio-mp3-22k.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=2.5' -f lavfi -i "$(tone 44100)" \
  -c:v libx264 -preset medium -crf 45 -bf 3 -g 24 -c:a libmp3lame -b:a 32k \
  -metadata:s:a:0 language=fra h264-mp3.mp4
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:audio-mp3-22k.mp4 -map 0:a:0 \
  -sn -dn -max_muxing_queue_size 2048 -c:a copy -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 1 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/seg%d.ts' hls/ffmpeg.m3u8
for segment in hls/seg*.ts; do
  n=${segment#hls/seg}
  mv "$segment" "audio-mp3-22k-mp4.${n%.ts}.ts"
done
mv hls/ffmpeg.m3u8 audio-mp3-22k-mp4.m3u8
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:h264-mp3.mp4 -map 0:0 -map 0:1 -sn -dn \
  -max_muxing_queue_size 2048 -c:v copy -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe \
  -c:a copy -avoid_negative_ts disabled -hls_segment_options avoid_negative_ts=disabled \
  -f hls -hls_time 0.001 -hls_list_size 0 -hls_segment_type mpegts -start_number 0 \
  -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
for chunk in hls/c*.ts; do
  n=${chunk#hls/c}
  mv "$chunk" "h264-mp3-mp4.${n%.ts}.ts"
done
rm -r hls
