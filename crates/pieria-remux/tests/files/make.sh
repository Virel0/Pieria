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
  -c:v libx265 -preset fast -crf 45 -x265-params log-level=error:bframes=3:keyint=24:info=0 \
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

# H.264 without B-frames with AAC at 44.1 kHz starting 0.7 ms in, its first frame stored at
# 1 ms: ffmpeg expects the first frame at 0 and writes it at 0.5 ms. Its chunks, one per
# keyframe, with Melete's copy options for MPEG-TS, named h264-near-zero-mkv.N.ts.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=2.5' -c:v libx264 \
  -preset medium -crf 45 -bf 0 -g 24 near-zero-video.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 44100)" -c:a aac -b:a 32k -ac 1 near-zero-audio.aac
# shellcheck disable=SC2086
ffmpeg $quiet -i near-zero-video.mkv -itsoffset 0.0007 -i near-zero-audio.aac -map 0:v \
  -map 1:a -c copy h264-near-zero.mkv
rm near-zero-video.mkv near-zero-audio.aac
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:h264-near-zero.mkv -map 0:0 -map 0:1 \
  -sn -dn -max_muxing_queue_size 2048 -c:v copy \
  -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe -c:a copy -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 0.001 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
for chunk in hls/c*.ts; do
  n=${chunk#hls/c}
  mv "$chunk" "h264-near-zero-mkv.${n%.ts}.ts"
done
rm -r hls

# Audio alone whose list lengths need more than the codec's frame: MP2 at 22.05 kHz in
# Matroska, written as MP3 (A_MPEG/L3) by ffmpeg's copy from MP4, whose frames hold 1,152
# samples where MP3's hold 576; the MP4 it came from, whose samples all last 1,152, and another
# lasting 2 s, whose last sample is shorter; and AAC at 44.1 kHz in M4A starting 1.3 ms in, whose
# first sample lasts 1,036 samples, which ffmpeg's list counts a segment's first frame as. Then
# their segments and lists from ffmpeg's HLS muxer, as for the audio alone above.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 22050)" -c:a mp2 -b:a 64k audio-mp2.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i audio-mp2.mp4 -c copy audio-mp2.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=frequency=440:sample_rate=22050:duration=2' -c:a mp2 -b:a 64k \
  audio-mp2-short.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 44100)" -c:a aac -b:a 32k -ac 1 late.aac
# shellcheck disable=SC2086
ffmpeg $quiet -itsoffset 0.0013 -i late.aac -c copy late.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -i late.mkv -c copy audio-late.m4a
rm late.aac late.mkv
for file in audio-mp2.mkv audio-mp2.mp4 audio-mp2-short.mp4 audio-late.m4a; do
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

# H.264 with E-AC-3 at 44.1 kHz, its frames laced four to a block by relace.py, the last four
# in a BlockGroup lasting 120 ms: a frame lasts 34.83 ms, so placing them through the block's
# duration and placing them a DefaultDuration apart give different times. ffmpeg keeps E-AC-3's
# stored times, so its chunks show the placement alone. Then ffmpeg's chunks, one per keyframe,
# of that file, of h264-bframes.mp4, whose audio track's language is `und`, of h264-aac.mkv
# (below), and of h264-bframes.mkv, whose first frames' decode times ffmpeg steps by whole
# milliseconds, with Melete's copy options for MPEG-TS, named NAME.N.ts.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=2.5' \
  -f lavfi -i 'sine=frequency=440:sample_rate=44100:duration=2.5' \
  -c:v libx264 -preset medium -crf 45 -bf 3 -g 24 -c:a eac3 -b:a 32k -ac 1 video-unlaced.mkv
python3 relace.py video-unlaced.mkv video-laced.mkv 2 4 120
rm video-unlaced.mkv
# H.264 at 24 fps with AAC at 44.1 kHz in Matroska, whose times ffmpeg counts in samples:
# its chunks, and those of ffmpeg's copy from its second keyframe as Melete restarts one (just
# past the keyframe, with the audio decoded before its decode time, 0.917 s, dropped), named
# h264-aac-mkv-from1.N.ts.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=2.5' -f lavfi -i "$(tone 44100)" \
  -c:v libx264 -preset medium -crf 45 -bf 3 -g 24 -c:a aac -b:a 32k -ac 1 h264-aac.mkv
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -noaccurate_seek -ss 1.130934 \
  -i file:h264-aac.mkv -map 0:0 -map 0:1 -sn -dn -max_muxing_queue_size 2048 -c:v copy \
  -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe -c:a copy \
  -bsf:a "noise=drop='lt(dts*tb,0.917000)'" -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 0.001 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
for chunk in hls/c*.ts; do
  n=${chunk#hls/c}
  mv "$chunk" "h264-aac-mkv-from1.${n%.ts}.ts"
done
rm -r hls
# H.264 without B-frames, decoded from 0, with AAC at 48 kHz whose first frame comes 21 ms
# before it: ffmpeg's first chunk holds that audio after the first keyframe.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=2.5' -f lavfi -i "$(tone 48000)" \
  -c:v libx264 -preset medium -crf 45 -bf 0 -g 24 -c:a aac -b:a 32k -ac 1 h264-lead.mkv
for file in video-laced.mkv h264-bframes.mp4 h264-aac.mkv h264-bframes.mkv h264-lead.mkv; do
  name=${file%.*}-${file##*.}
  mkdir hls
  ffmpeg -hide_banner -nostdin -v error -y -copyts -i "file:$file" -map 0:0 -map 0:1 -sn -dn \
    -max_muxing_queue_size 2048 -c:v copy -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe \
    -c:a copy -avoid_negative_ts disabled -hls_segment_options avoid_negative_ts=disabled \
    -f hls -hls_time 0.001 -hls_list_size 0 -hls_segment_type mpegts -start_number 0 \
    -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
  for chunk in hls/c*.ts; do
    n=${chunk#hls/c}
    mv "$chunk" "$name.${n%.ts}.ts"
  done
  rm -r hls
done

# h264-bframes.mkv with its H.264 track's language element (7 bytes) made a codec delay of
# 1.5 ms (7 bytes too), as pieria-cli's tests make it, and ffmpeg's copy of it from its second
# keyframe, at 1.998 s, decoded at 1.831 s, as Melete restarts one: h264-bframes-delay-from1.0.ts.
python3 -c "
import sys
data = bytearray(open('h264-bframes.mkv', 'rb').read())
at = data.find(bytes([0x22, 0xB5, 0x9C, 0x83]) + b'und')
data[at:at + 7] = bytes([0x56, 0xAA, 0x84, 0x00, 0x16, 0xE3, 0x60])
open('delay.mkv', 'wb').write(data)"
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -noaccurate_seek -ss 2.128934 \
  -i file:delay.mkv -map 0:0 -map 0:1 -sn -dn -max_muxing_queue_size 2048 -c:v copy \
  -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe -c:a copy \
  -bsf:a "noise=drop='lt(dts*tb,1.831000)'" -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 0.001 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
mv hls/c0.ts h264-bframes-delay-from1.0.ts
rm -r hls delay.mkv

# Audio stored before a keyframe in its cluster, as a muxer that orders blocks by their times
# does: h264-aac.mkv with the three AAC frames shown before each keyframe but decoded after it
# moved before it by premove.py, and ffmpeg's copy from its second keyframe, as Melete restarts
# one, which skips them: h264-aac-pre-mkv-from1.N.ts.
python3 premove.py h264-aac.mkv h264-aac-pre.mkv 1 2 3
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -noaccurate_seek -ss 1.130934 \
  -i file:h264-aac-pre.mkv -map 0:0 -map 0:1 -sn -dn -max_muxing_queue_size 2048 -c:v copy \
  -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe -c:a copy \
  -bsf:a "noise=drop='lt(dts*tb,0.917000)'" -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 0.001 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
for chunk in hls/c*.ts; do
  n=${chunk#hls/c}
  mv "$chunk" "h264-aac-pre-mkv-from1.${n%.ts}.ts"
done
rm -r hls

# A seam: H.264 at 24 fps without B-frames, with AAC at 44.1 kHz starting 72.45 ms in, so the
# frame stored at the 2 s keyframe's time is counted a fraction of a millisecond before it.
# ffmpeg's copy from the start puts it before the keyframe; its copy from that keyframe, as
# Melete restarts one, puts it after: h264-seam-mkv-from2.0.ts.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=3' -c:v libx264 -preset medium \
  -crf 45 -bf 0 -g 24 seam-video.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=frequency=440:sample_rate=44100:duration=3' -c:a aac -b:a 32k \
  -ac 1 seam-audio.aac
# shellcheck disable=SC2086
ffmpeg $quiet -i seam-video.mkv -itsoffset 0.07245 -i seam-audio.aac -map 0:v -map 1:a -c copy \
  h264-seam.mkv
rm seam-video.mkv seam-audio.aac
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -noaccurate_seek -ss 2.000500 \
  -i file:h264-seam.mkv -map 0:0 -map 0:1 -sn -dn -max_muxing_queue_size 2048 -c:v copy \
  -bsf:v h264_mp4toannexb,dump_extra=freq=keyframe -c:a copy \
  -bsf:a "noise=drop='lt(dts*tb,2.000000)'" -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 0.001 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
mv hls/c0.ts h264-seam-mkv-from2.0.ts
rm -r hls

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

# HEVC at 24 fps with AAC at 44.1 kHz in Matroska, and the same copied into MP4, whose times
# then jitter by a sample: ffmpeg's fMP4 copies of each with Melete's options, its init segment
# and a fragment per keyframe, named NAME.init.mp4 and NAME.N.m4s. From Matroska it counts the
# audio in samples and starts each fragment where the last one ended; from MP4 it keeps the
# stored times.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=24:duration=2.5' -f lavfi -i "$(tone 44100)" \
  -c:v libx265 -preset fast -crf 45 -x265-params log-level=error:bframes=3:keyint=24:info=0 \
  -c:a aac -b:a 32k -ac 1 hevc-aac.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-aac.mkv -c copy -tag:v hvc1 hevc-aac.mp4
# The Matroska file with its blocks in the order they're shown, so that the audio
# due from each keyframe's decode time starts in the cluster before the keyframe's.
python3 -B show-order.py hevc-aac.mkv hevc-show-order.mkv
options=avoid_negative_ts=disabled:use_editlist=0:movflags=+skip_sidx+frag_discont
for file in hevc-aac.mkv hevc-aac.mp4; do
  name=${file%.*}-${file##*.}
  mkdir hls
  ffmpeg -hide_banner -nostdin -v error -y -copyts -i "file:$file" -map 0:0 -map 0:1 -sn -dn \
    -max_muxing_queue_size 2048 -c:v copy -tag:v hvc1 -c:a copy -avoid_negative_ts disabled \
    -hls_segment_options "$options" \
    -f hls -hls_time 0.001 -hls_list_size 0 -hls_segment_type fmp4 \
    -hls_fmp4_init_filename init.mp4 -start_number 0 -output_ts_offset 10.000 \
    -hls_segment_filename 'hls/c%d.m4s' hls/ffmpeg.m3u8
  mv hls/init.mp4 "$name.init.mp4"
  for chunk in hls/c*.m4s; do
    n=${chunk#hls/c}
    mv "$chunk" "$name.${n%.m4s}.m4s"
  done
  rm -r hls
done

# HEVC at 25 fps in open groups of pictures, from x265 through a transport stream, whose muxer
# adds an access unit delimiter to every frame and keeps the parameter sets before each
# keyframe. The same frames copied into AVI, without presentation times, and into Matroska,
# with them. Then ffmpeg's copies of the Matroska file with Melete's options: MPEG-TS chunks
# with HEVC's conversion, NAME.N.ts, and fMP4 as above. Pieria's copies of the AVI file must
# match them.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=25:duration=2.4' -c:v libx265 -preset fast \
  -crf 45 -x265-params log-level=error:bframes=3:keyint=30:info=0 -f mpegts hevc-copy.ts
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-copy.ts -c copy -tag:v HEVC -r 25 -avoid_negative_ts make_zero hevc-copy.avi
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-copy.ts -c copy hevc-copy.mkv
rm hevc-copy.ts
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:hevc-copy.mkv -map 0:0 -sn -dn \
  -max_muxing_queue_size 2048 -c:v copy -bsf:v hevc_mp4toannexb,dump_extra=freq=keyframe \
  -avoid_negative_ts disabled -hls_segment_options avoid_negative_ts=disabled -f hls \
  -hls_time 0.001 -hls_list_size 0 -hls_segment_type mpegts -start_number 0 \
  -hls_segment_filename 'hls/c%d.ts' hls/ffmpeg.m3u8
for chunk in hls/c*.ts; do
  n=${chunk#hls/c}
  mv "$chunk" "hevc-copy-mkv.${n%.ts}.ts"
done
rm -r hls
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:hevc-copy.mkv -map 0:0 -sn -dn \
  -max_muxing_queue_size 2048 -c:v copy -tag:v hvc1 -avoid_negative_ts disabled \
  -hls_segment_options "$options" -f hls -hls_time 0.001 -hls_list_size 0 \
  -hls_segment_type fmp4 -hls_fmp4_init_filename init.mp4 -start_number 0 \
  -output_ts_offset 10.000 -hls_segment_filename 'hls/c%d.m4s' hls/ffmpeg.m3u8
mv hls/init.mp4 hevc-copy-mkv.init.mp4
for chunk in hls/c*.m4s; do
  n=${chunk#hls/c}
  mv "$chunk" "hevc-copy-mkv.${n%.m4s}.m4s"
done
rm -r hls

# The same video with 24-bit FLAC that starts 100 ms late, in Matroska, and ffmpeg's fMP4 copy
# of it with the audio converted to FLAC as Melete asks where a player takes it, in frames of
# 4,096 samples. Pieria's copy must hold the same samples at the same times, the same frames of
# each track in each segment.
# shellcheck disable=SC2086
ffmpeg $quiet -i hevc-copy.mkv -itsoffset 0.1 -f lavfi \
  -i 'aevalsrc=0.02*sin(1000*t)|0.01*sin(700*t):s=16000:d=2.3' \
  -map 0:v -map 1:a -c:v copy -c:a flac -sample_fmt s32 -bits_per_raw_sample 24 hevc-flac.mkv
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:hevc-flac.mkv -map 0:0 -map 0:1 -sn -dn \
  -max_muxing_queue_size 2048 -c:v copy -tag:v hvc1 -c:a flac -frame_size 4096 -ac 2 \
  -avoid_negative_ts disabled -hls_segment_options "$options" -f hls -hls_time 0.001 \
  -hls_list_size 0 -hls_segment_type fmp4 -hls_fmp4_init_filename init.mp4 -start_number 0 \
  -output_ts_offset 10.000 -hls_segment_filename 'hls/c%d.m4s' hls/ffmpeg.m3u8
mv hls/init.mp4 hevc-flac-mkv.init.mp4
for chunk in hls/c*.m4s; do
  n=${chunk#hls/c}
  mv "$chunk" "hevc-flac-mkv.${n%.m4s}.m4s"
done
rm -r hls

# The same with AAC, in fMP4 and in MPEG-TS.
for kind in fmp4 mpegts; do
  mkdir hls
  if [ $kind = fmp4 ]; then
    ext=m4s
    segments="-tag:v hvc1 -hls_segment_options $options -hls_fmp4_init_filename init.mp4"
  else
    ext=ts
    segments='-hls_segment_options avoid_negative_ts=disabled'
    segments="$segments -bsf:v hevc_mp4toannexb,dump_extra=freq=keyframe"
  fi
  # shellcheck disable=SC2086
  ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:hevc-flac.mkv -map 0:0 -map 0:1 \
    -sn -dn -max_muxing_queue_size 2048 -c:v copy -c:a aac -ac 2 -b:a 192k \
    -avoid_negative_ts disabled $segments -f hls -hls_time 0.001 -hls_list_size 0 \
    -hls_segment_type $kind -start_number 0 -output_ts_offset 10.000 \
    -hls_segment_filename "hls/c%d.$ext" hls/ffmpeg.m3u8
  if [ $kind = fmp4 ]; then mv hls/init.mp4 hevc-aac-made.init.mp4; fi
  for chunk in hls/c*; do
    mv "$chunk" "hevc-aac-made.${chunk#hls/c}"
  done
  rm -r hls
done

# 14 s of bursts of tone in FLAC beside HEVC, longer than the 512 to 528 frames of 1,024 samples
# that a copy from a later segment encodes before its first.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc=s=64x64:r=2 \
  -f lavfi -i 'aevalsrc=0.02*sin(3000*t)*gt(sin(5*t)\,0.6):s=48000' -t 14 \
  -c:v libx265 -preset fast -crf 45 -x265-params log-level=error:bframes=0:keyint=4:info=0 \
  -c:a flac -sample_fmt s16 hevc-flac-long.mkv

# AAC in LATM at 48 kHz, from ffmpeg's encoder through a transport stream into Matroska, which
# ffmpeg writes as an A_MS/ACM track of LOAS frames. Then the segments ffmpeg's HLS muxer makes
# of it with Melete's copy options and no video, as for the audio alone above. ffmpeg's MP4
# muxer refuses LATM, so there's no fMP4 copy.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(tone 48000)" -c:a aac -b:a 32k -f mpegts -mpegts_flags latm \
  latm.ts
# shellcheck disable=SC2086
ffmpeg $quiet -i latm.ts -c copy audio-latm.mkv
rm latm.ts
mkdir hls
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:audio-latm.mkv -map 0:a:0 \
  -sn -dn -max_muxing_queue_size 2048 -c:a copy -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 1 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename 'hls/seg%d.ts' hls/ffmpeg.m3u8
for segment in hls/seg*.ts; do
  n=${segment#hls/seg}
  mv "$segment" "audio-latm-mkv.${n%.ts}.ts"
done
mv hls/ffmpeg.m3u8 audio-latm-mkv.m3u8
rm -r hls

# For copies into Matroska: the HDR10 test file of pieria-mkv in MP4, where ffmpeg writes its
# colour as `colr`, its mastering display as `mdcv`, its light levels as `clli` and its rotation
# as the track header's matrix; and the H.264 file with its audio twice, in German and French, the
# French track the default, a second of it.
# shellcheck disable=SC2086
ffmpeg $quiet -i ../../../pieria-mkv/tests/files/hevc-mastering.mkv -c copy -tag:v hvc1 hevc-hdr.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-bframes.mp4 -t 1 -map 0:v -map 0:a -map 0:a -c copy \
  -metadata:s:a:0 language=deu -metadata:s:a:1 language=fra \
  -disposition:a:0 0 -disposition:a:1 default h264-languages.mp4

# A fragmented copy of the H.264 file whose fragments aren't interleaved: every video fragment,
# then every audio fragment, as tracks-apart.py moves them.
# shellcheck disable=SC2086
ffmpeg $quiet -i h264-bframes.mp4 -c copy \
  -movflags frag_keyframe+empty_moov+separate_moof+default_base_moof fragmented.mp4
python3 -I tracks-apart.py fragmented.mp4 h264-tracks-apart.mp4
# The same with the audio's fragments first, so a restart finds its audio before the keyframe.
python3 -I tracks-apart.py fragmented.mp4 h264-audio-apart-first.mp4 last-first
rm fragmented.mp4

# A hostile index: the AAC file's 119 samples made chunks of their own, all at the media data's
# start and each as long as all of it, as overlap.py rewrites them.
python3 -I overlap.py audio-aac.mp4 audio-overlapping.mp4

# H.264 in AVI with a slice per macroblock, as broadcast and hardware encoders cut pictures
# into many slices: 300 slices a picture, each after a 3-byte start code, which the copy turns
# into a 4-byte length, so the copy holds more bytes than the file.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'color=c=gray:size=320x240:rate=12:duration=2' \
  -c:v libx264 -preset fast -crf 51 -x264-params log-level=error:slice-max-mbs=1:keyint=24 \
  -pix_fmt yuv420p h264-slices.avi

# Empty samples: the fragmented H.264 file with three fragments of 10,000 empty audio samples
# each after it, as empty-samples.py appends them: 30,000 samples in a file of 15 KB.
python3 -I empty-samples.py h264-tracks-apart.mp4 h264-empty-samples.mp4 2 3 10000

# HEVC and AAC in MP4 stored a second of a track at a time, the audio's chunk first, as muxers
# that write by the chunk may store them: hevc-aac.mp4 with its samples moved by audio-first.py.
python3 -I audio-first.py hevc-aac.mp4 hevc-audio-first.mp4 1

# Transport streams to copy from: H.264 with B-frames and AAC, and HEVC with AC-3 in packets with
# arrival times, a keyframe a second, as ffmpeg's muxer cuts the audio's frames into packets
# anywhere. Then ffmpeg's copy of each into MPEG-TS and fMP4 segments, one per keyframe.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=12:duration=4' -f lavfi \
  -i 'sine=frequency=440:sample_rate=48000:duration=4' \
  -c:v libx264 -preset medium -crf 45 -bf 3 -g 12 -c:a aac -b:a 24k -ac 1 from-ts-h264.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'testsrc2=size=64x48:rate=12:duration=4' -f lavfi \
  -i 'sine=frequency=440:sample_rate=48000:duration=4' -c:v libx265 -preset fast -crf 45 \
  -x265-params log-level=error:bframes=3:keyint=12:min-keyint=12:info=0 -c:a ac3 -b:a 48k -ac 1 \
  from-ts-hevc.m2ts
for file in from-ts-h264.ts from-ts-hevc.m2ts; do
  name=${file%.*}
  case $name in
    *hevc) fmp4='-tag:v hvc1' ;;
    *) fmp4='-bsf:a aac_adtstoasc' ;;
  esac
  for kind in mpegts fmp4; do
    options='' extension=ts segment=avoid_negative_ts=disabled
    if [ $kind = fmp4 ]; then
      # Times in the fragments rather than in an edit list, as Melete asks for them.
      options=$fmp4 extension=m4s segment=$segment:use_editlist=0:movflags=+skip_sidx+frag_discont
    fi
    mkdir hls
    # shellcheck disable=SC2086
    ffmpeg -hide_banner -nostdin -v error -y -copyts -i "file:$file" -map 0:0 -map 0:1 -c copy \
      $options -avoid_negative_ts disabled -hls_segment_options "$segment" \
      -f hls -hls_time 0.001 -hls_list_size 0 -hls_segment_type $kind \
      -hls_fmp4_init_filename init.mp4 -hls_segment_filename "hls/c%d.$extension" hls/ffmpeg.m3u8
    for chunk in hls/c*.$extension; do
      n=${chunk#hls/c}
      mv "$chunk" "$name.${n%.*}.$extension"
    done
    [ $kind = mpegts ] || mv hls/init.mp4 "$name.init.mp4"
    rm -r hls
  done
done
