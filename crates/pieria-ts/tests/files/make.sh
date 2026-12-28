#!/bin/sh
# Makes the MPEG transport stream test files in this folder, with ffmpeg run as a black box.
# Each holds two seconds of generated picture and tone: nothing from a real library. Run it
# from this folder; the files are committed, so this is only needed to change them.
set -eu

picture='testsrc2=size=64x48:rate=24:duration=2'
tone='sine=frequency=440:sample_rate=48000:duration=2'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264 with a key frame every second, and AAC in French.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx264 -preset ultrafast -crf 40 -g 24 \
  -c:a aac -b:a 32k -ac 2 -metadata:s:a:0 language=fra \
  h264-aac.ts

# HEVC and AC-3 with 192-byte packets, as Blu-ray's .m2ts has them.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libx265 -preset ultrafast -crf 40 -g 24 -x265-params log-level=error:info=0 \
  -c:a ac3 -b:a 96k \
  -f mpegts -mpegts_m2ts_mode 1 hevc-ac3.m2ts

# Three AAC streams marked for the hard of hearing, for the visually impaired, and neither, in
# their ISO 639 language descriptors.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=frequency=440:duration=0.5' \
  -f lavfi -i 'sine=frequency=660:duration=0.5' -f lavfi -i 'sine=frequency=880:duration=0.5' \
  -map 0 -map 1 -map 2 -c:a aac -b:a 24k \
  -metadata:s:a:0 language=eng -disposition:a:0 hearing_impaired \
  -metadata:s:a:1 language=deu -disposition:a:1 visual_impaired \
  -metadata:s:a:2 language=fra \
  aac-purposes.ts

# Blu-ray LPCM: mono, 96 kHz, 24 bits.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=frequency=440:sample_rate=96000:duration=0.05' \
  -af aformat=sample_fmts=s32 -c:a pcm_bluray -f mpegts -mpegts_m2ts_mode 1 lpcm.m2ts

# Stereo HE-AAC from Apple's encoder, through ffmpeg's AudioToolbox wrapper, where ffmpeg has
# it: its frames end with SBR data, as ADTS's header says nothing of it.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=1' -ac 2 \
  -c:a aac_at -profile:a 4 he-aac.ts

# Interlaced MPEG-2 video, top field first, for a 16:9 picture.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=25:duration=0.5' -vf setfield=tff \
  -flags +ilme+ildct -aspect 16:9 -c:v mpeg2video -g 12 mpeg2-interlaced.ts

# For the writer: one second of H.264 with a keyframe every half second and B-frames, in MP4,
# with AAC in French, AC-3 (the video's second keyframe an open-GOP one), E-AC-3 and MP3; and
# the chunks ffmpeg's HLS muxer makes of each with the options Melete's copy job passes it,
# named NAME.0.ts, NAME.1.ts.
picture='testsrc2=size=64x48:rate=24:duration=1'
tone='sine=frequency=440:sample_rate=48000:duration=1'
video='-c:v libx264 -preset fast -crf 40 -x264-params keyint=12:min-keyint=12:scenecut=0'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $video \
  -c:a aac -b:a 32k -metadata:s:a:0 language=fra copy-aac.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $video:open-gop=1 \
  -c:a ac3 -b:a 32k copy-ac3.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $video -c:a eac3 -b:a 32k copy-eac3.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $video -c:a libmp3lame -b:a 32k \
  copy-mp3.mp4
for name in copy-aac copy-ac3 copy-eac3 copy-mp3; do
  mkdir hls
  ffmpeg -hide_banner -nostdin -v error -y -copyts -i "file:$name.mp4" -map 0:0 -map 0:1 \
    -sn -dn -max_muxing_queue_size 2048 -c:v copy \
    -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe -c:a copy -avoid_negative_ts disabled \
    -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 0.001 -hls_list_size 0 \
    -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
  for chunk in hls/c*.ts; do
    n=${chunk#hls/c}
    mv "$chunk" "$name.${n%.ts}.ts"
  done
  rm -r hls
done

# Program streams: one second of MPEG-2 with a keyframe every half second and B-frames, with
# AC-3, and the same started 0.4 seconds before the 33-bit clock wraps.
picture='testsrc2=size=64x48:rate=25:duration=1'
tone='sine=frequency=440:sample_rate=48000:duration=1'
video='-c:v mpeg2video -g 12 -bf 2'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $video -c:a ac3 -b:a 64k ps-ac3.vob
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $video -c:a ac3 -b:a 64k \
  -output_ts_offset 95443.34 ps-wrap.vob
# As DVD players take it, with navigation packets, in 16:9, with MP2.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" $video -aspect 16:9 -c:a mp2 -b:a 64k \
  -f dvd ps-nav.mpg
# DVD's other audio, before the video: LPCM in stereo at 16 bits and 5.1 at 24, and DTS.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "${tone%1}0.05" -f lavfi -i "${picture%1}0.08" -map 0 -map 0 -map 0 \
  -map 1 $video -c:a:0 pcm_dvd -ac:a:0 2 -sample_fmt:a:0 s16 -c:a:1 pcm_dvd -ac:a:1 6 \
  -sample_fmt:a:1 s32 -c:a:2 dca -strict -2 -b:a:2 768k ps-audio.vob
# DVD subpictures, from this project's own, half a second in.
# shellcheck disable=SC2086
ffmpeg $quiet -i ps-ac3.vob -itsoffset -0.5 -i ../../../pieria-subs/tests/files/vobsub.mkv \
  -map 0:v -map 1:s:0 -c copy -t 1 ps-subpictures.vob
# MPEG-1's system stream: sound alone, and with MPEG-1 video of 60 frames.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "${tone%1}0.1" -c:a mp2 -b:a 64k -f mpeg mpeg1-system.mpg
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=64x48:rate=25" -f lavfi -i "sine=f=440:r=44100" -t 2.4 \
  -c:v mpeg1video -bf 2 -g 12 -q:v 8 -c:a mp2 -b:a 64k -f mpeg mpeg1-video.mpg
# Its first two packs, then two thousand video packets without data, for the fuzzer to start from.
# shellcheck disable=SC2046
{
  head -c 4096 ps-ac3.vob
  printf '\000\000\001\340\000\003\200\000\000%.0s' $(seq 2000)
} >ps-empty.vob
