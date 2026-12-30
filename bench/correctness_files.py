"""The files `correctness.py` compares on: short clips of synthetic pictures and sound that ffmpeg
writes in the many ways files in real libraries differ. Each variant is a name and ffmpeg's
arguments; `{V}` and the like stand for the sources below. Those made from another variant come
after it. What the ffmpeg here can't write is left out and named."""
import random
import shlex
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SUBTITLES = ROOT / "crates/pieria-subs/tests/files"
FONT = ROOT / "crates/pieria-ass/fonts/NotoSans-Regular.ttf"


def lavfi(graph):
    return f"-f lavfi -i {shlex.quote(graph)}"


def tones(count, layout, rate=48000, seconds=4):
    """A tone of its own for each channel, so that channels in the wrong place show, over noise."""
    parts = "|".join(f"0.2*sin({220 * (n + 1)}*2*PI*t)+0.02*(random({n})-0.5)" for n in range(count))
    return lavfi(f"aevalsrc={parts}:c={layout}:s={rate}:d={seconds}")


SOURCES = {
    "V": lavfi("testsrc2=s=320x180:r=24:d=4"),
    "V25": lavfi("testsrc2=s=320x180:r=25:d=4"),
    "V23": lavfi("testsrc2=s=320x180:r=24000/1001:d=4"),
    "V50": lavfi("testsrc2=s=320x180:r=50:d=4"),
    "V59": lavfi("testsrc2=s=320x180:r=60000/1001:d=4"),
    "V29": lavfi("testsrc2=s=720x480:r=30000/1001:d=4"),
    "VSD": lavfi("testsrc2=s=720x576:r=25:d=4"),
    "M": lavfi("mandelbrot=s=640x360:r=24:end_scale=0.05,trim=duration=3"),
    "ODD": lavfi("testsrc2=s=322x182:r=24:d=3"),
    "TINY": lavfi("testsrc2=s=32x32:r=24:d=3"),
    "V1080": lavfi("testsrc2=s=1920x1080:r=24:d=2"),
    "A": tones(2, "stereo"),
    "A1": tones(1, "mono"),
    "A3": tones(3, "2.1"),
    "A4": tones(4, "quad"),
    "A5": tones(5, "5.0"),
    "A6": tones(6, "5.1"),
    "A7": tones(7, "6.1"),
    "A8": tones(8, "7.1"),
    "A44": tones(2, "stereo", 44100),
    "A32": tones(2, "stereo", 32000),
    "A22": tones(2, "stereo", 22050),
    "A11": tones(1, "mono", 11025),
    "A96": tones(2, "stereo", 96000),
    "A192": tones(2, "stereo", 192000, 2),
    "X264": "-pix_fmt yuv420p -c:v libx264 -preset veryfast -crf 23 -g 48",
    "X10": "-pix_fmt yuv420p10le -c:v libx264 -preset veryfast -crf 23 -g 48",
    "X265": "-pix_fmt yuv420p -c:v libx265 -preset veryfast -crf 25 -g 48",
    "X265T": "-pix_fmt yuv420p10le -c:v libx265 -preset veryfast -crf 25 -g 48",
    "QUIET": "log-level=error",
    "AV1": "-pix_fmt yuv420p10le -c:v libsvtav1 -preset 10 -crf 35 -g 48 -svtav1-params film-grain=0",
    "VP9": "-pix_fmt yuv420p -c:v libvpx-vp9 -b:v 600k -deadline realtime -cpu-used 8 -g 48",
    "MP2V": "-pix_fmt yuv420p -c:v mpeg2video -b:v 3M -g 12 -bf 2",
    "XVID": "-pix_fmt yuv420p -c:v mpeg4 -vtag XVID -q:v 4 -g 48",
    # Without noise bands, whose noise each decoder draws for itself.
    "AAC": "-c:a aac -aac_pns 0 -b:a 160k",
}

VIDEO = {
    # H.264: structure, size, rate, colour, in Matroska.
    "h264-plain.mkv": "{V} {A} {X264} {AAC}",
    "h264-baseline.mkv": "{V} {A} {X264} -profile:v baseline {AAC}",
    "h264-pyramid.mkv": "{M} {X264} -bf 7 -x264-params b-pyramid=normal:b-adapt=0:ref=5",
    "h264-open-gop.mkv": "{M} {A} {X264} -bf 3 -x264-params open-gop=1:keyint=24 {AAC}",
    "h264-long-gop.mkv": "{V} {A} {X264} -g 9999 -sc_threshold 0 {AAC}",
    "h264-intra.mkv": "{V} {A} {X264} -g 1 {AAC}",
    "h264-intra-refresh.mkv": "{V} {X264} -x264-params intra-refresh=1:keyint=24",
    "h264-interlaced.mkv": "{VSD} {A} -vf interlace {X264} -flags +ildct+ilme -x264-params tff=1 {AAC}",
    "h264-interlaced-bff.ts": "{VSD} {A} -vf interlace=scan=bff {X264} -flags +ildct+ilme -x264-params bff=1 {AAC}",
    "h264-fake-interlaced.mkv": "{V25} {X264} -x264-params fake-interlaced=1",
    "h264-odd.mkv": "{ODD} {X264}",
    "h264-tiny.mkv": "{TINY} {X264}",
    "h264-444-odd.mkv": "{ODD} -vf crop=321:181:0:0 -pix_fmt yuv444p -c:v libx264 -preset veryfast",
    "h264-422.mkv": "{V} -pix_fmt yuv422p -c:v libx264 -preset veryfast",
    "h264-422-10.mkv": "{V} -pix_fmt yuv422p10le -c:v libx264 -preset veryfast",
    "h264-1080.mkv": "{V1080} {X264}",
    "h264-1080.mp4": "{V1080} {X264}",
    "h264-10.mkv": "{V} {A} {X10} {AAC}",
    "h264-gray.mkv": "{V} -pix_fmt gray -c:v libx264 -preset veryfast",
    "h264-lossless.mkv": "{V} -pix_fmt yuv420p -c:v libx264 -preset veryfast -qp 0",
    "h264-full-range.mkv": "{V} -vf scale=out_range=full {X264} -color_range pc",
    "h264-bt709.mkv": "{V} {X264} -color_primaries bt709 -color_trc bt709 -colorspace bt709 -color_range tv",
    "h264-bt601.mkv": "{VSD} {X264} -color_primaries bt470bg -color_trc smpte170m -colorspace bt470bg",
    "h264-sar.mkv": "{V29} -vf setsar=32/27 {X264}",
    "h264-sar.mp4": "{V29} -vf setsar=32/27 {X264}",
    "h264-sar-container.mkv": "{V29} -vf setsar=1 {X264} -aspect 16:9",
    "h264-slices.mkv": "{M} {X264} -slices 4",
    "h264-weighted.mkv": "{V} -vf fade=in:0:48 {X264} -x264-params weightp=2:weightb=1",
    "h264-no-deblock.mkv": "{M} {X264} -x264-params no-deblock=1",
    "h264-cavlc.mkv": "{M} {X264} -coder 0",
    "h264-no-bframes.ts": "{V} {A} {X264} -bf 0 {AAC}",
    # Rates and times.
    "h264-23.976.mkv": "{V23} {A} {X264} {AAC}",
    "h264-23.976.mp4": "{V23} {A} {X264} {AAC}",
    "h264-23.976.ts": "{V23} {A} {X264} {AAC}",
    "h264-50.mkv": "{V50} {A} {X264} {AAC}",
    "h264-59.94.mkv": "{V59} {A} {X264} {AAC}",
    "h264-59.94.mp4": "{V59} {A} {X264} {AAC}",
    "h264-59.94.ts": "{V59} {A} {X264} {AAC}",
    "h264-vfr.mkv": "{V} {A} -vf select='not(between(mod(n\\,24)\\,5\\,9))' -fps_mode vfr {X264} {AAC}",
    "h264-vfr.mp4": "{V} {A} -vf select='not(between(mod(n\\,24)\\,5\\,9))' -fps_mode vfr {X264} {AAC}",
    "h264-vfr.ts": "{V} {A} -vf select='not(between(mod(n\\,24)\\,5\\,9))' -fps_mode vfr {X264} {AAC}",
    "h264-gap.mkv": "{V} {A} -vf select='not(between(t\\,1.5\\,2.5))' -af aselect='not(between(t\\,1.5\\,2.5))' -fps_mode vfr {X264} {AAC}",
    "h264-gap.ts": "{V} {A} -vf select='not(between(t\\,1.5\\,2.5))' -fps_mode vfr {X264} {AAC}",
    "h264-gap.mp4": "{V} {A} -vf select='not(between(t\\,1.5\\,2.5))' -fps_mode vfr {X264} {AAC}",
    "h264-start-10s.mkv": "{V} {A} {X264} {AAC} -output_ts_offset 10",
    "h264-start-10s.mp4": "{V} {A} {X264} {AAC} -output_ts_offset 10",
    "h264-start-10s.ts": "{V} {A} {X264} {AAC} -output_ts_offset 10",
    "h264-wrap.ts": "{V} {A} {X264} {AAC} -output_ts_offset 95440.3",
    "h264-wrap-audio.ts": "{V} {A} {X264} {AAC} -output_ts_offset 95441.6",
    "h264-negative.mkv": "{V} {A} {X264} {AAC} -output_ts_offset -0.5 -avoid_negative_ts disabled",
    "h264-negative.mp4": "{V} {A} {X264} {AAC} -output_ts_offset -0.5 -avoid_negative_ts disabled",
    "h264-audio-late.mkv": "{V} -itsoffset 1.25 {A} {X264} {AAC}",
    "h264-audio-late.mp4": "{V} -itsoffset 1.25 {A} {X264} {AAC}",
    "h264-audio-late.ts": "{V} -itsoffset 1.25 {A} {X264} {AAC}",
    "h264-audio-early.mkv": "-itsoffset 1.25 {V} {A} -map 0:v -map 1:a {X264} {AAC}",
    "h264-audio-early.mp4": "-itsoffset 1.25 {V} {A} -map 0:v -map 1:a {X264} {AAC}",
    "h264-audio-early.ts": "-itsoffset 1.25 {V} {A} -map 0:v -map 1:a {X264} {AAC}",
    "h264-audio-short.mkv": "{V} {A} -af atrim=0:1.5 {X264} {AAC}",
    "h264-audio-long.mp4": "{V} {A} -vf trim=0:2 {X264} {AAC}",
    # Containers.
    "h264-plain.mp4": "{V} {A} {X264} {AAC}",
    "h264-faststart.mp4": "{V} {A} {X264} {AAC} -movflags +faststart",
    "h264-plain.mov": "{V} {A} {X264} -c:a pcm_s16le",
    "h264-plain.ts": "{V} {A} {X264} {AAC}",
    "h264-plain.m2ts": "{V} {A6} {X264} -c:a ac3 -b:a 448k",
    "h264-plain.avi": "{V} {A} {X264} -bf 0 -c:a libmp3lame",
    "h264-bframes.avi": "{V} {A} {X264} -c:a ac3",
    "h264-fragmented.mp4": "{V} {A} {X264} {AAC} -movflags +frag_keyframe+empty_moov",
    "h264-fragmented-dash.mp4": "{V} {A} {X264} {AAC} -movflags +frag_keyframe+empty_moov+default_base_moof+negative_cts_offsets",
    "h264-fragmented-delay.mp4": "{V} {A} {X264} {AAC} -movflags +frag_keyframe+delay_moov",
    "h264-avc3.mp4": "{V} {X264} -tag:v avc3 -bsf:v dump_extra",
    "h264-no-edits.mp4": "{V} {A} {X264} {AAC} -use_editlist 0",
    "h264-timescale.mp4": "{V23} {A44} {X264} {AAC} -video_track_timescale 90000 -movie_timescale 48000",
    "h264-no-cues.mkv": "{V} {A} {X264} {AAC} -live 1",
    "h264-small-clusters.mkv": "{V} {A} {X264} {AAC} -cluster_time_limit 100",
    # H.265.
    "hevc-plain.mkv": "{V} {A} {X265} -x265-params {QUIET} -c:a ac3",
    "hevc-plain.mp4": "{V} {A} {X265} -x265-params {QUIET} -tag:v hvc1 {AAC}",
    "hevc-hev1.mp4": "{V} {A} {X265} -x265-params {QUIET} -tag:v hev1 {AAC}",
    "hevc-plain.ts": "{V} {A} {X265} -x265-params {QUIET} {AAC}",
    "hevc-plain.m2ts": "{V} {A6} {X265} -x265-params {QUIET} -c:a ac3",
    "hevc-10.mkv": "{V} {A} {X265T} -x265-params {QUIET} -c:a eac3",
    "hevc-hdr10.mkv": "{V} {X265T} -x265-params {QUIET}:hdr10=1:repeat-headers=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50):max-cll=1000,400",
    "hevc-hlg.mp4": "{V} {X265T} -x265-params {QUIET}:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc -tag:v hvc1",
    "hevc-open-gop.mkv": "{M} {X265} -bf 4 -x265-params {QUIET}:open-gop=1:keyint=24:b-pyramid=1",
    "hevc-open-gop.ts": "{M} {A} {X265} -bf 4 -x265-params {QUIET}:open-gop=1:keyint=24:b-pyramid=1 {AAC}",
    "hevc-closed-gop.mkv": "{M} {X265} -bf 8 -x265-params {QUIET}:open-gop=0:keyint=48:bframes=8",
    "hevc-odd.mkv": "{ODD} {X265} -x265-params {QUIET}",
    "hevc-tiny.mkv": "{TINY} {X265} -x265-params {QUIET}:ctu=16",
    "hevc-sar.mkv": "{V29} -vf setsar=32/27 {X265} -x265-params {QUIET}",
    "hevc-422-10.mkv": "{V} -pix_fmt yuv422p10le -c:v libx265 -preset veryfast -x265-params {QUIET}",
    "hevc-12.mkv": "{V} -pix_fmt yuv420p12le -c:v libx265 -preset veryfast -x265-params {QUIET}",
    "hevc-interlaced.mkv": "{VSD} -vf interlace,separatefields {X265} -x265-params {QUIET}:interlace=tff",
    "hevc-59.94.mkv": "{V59} {X265} -x265-params {QUIET}",
    "hevc-wpp-slices.mkv": "{M} {X265} -x265-params {QUIET}:slices=3:wpp=1",
    # AV1 and VP9.
    "av1-10.mkv": "{V} {A} {AV1} -c:a libopus",
    "av1-8.mkv": "{V} {A} -pix_fmt yuv420p -c:v libsvtav1 -preset 10 -crf 35 -c:a libopus",
    "av1.mp4": "{V} {A} {AV1} {AAC}",
    "av1.webm": "{V} {A} {AV1} -c:a libopus",
    "av1.ts": "{V} {AV1}",
    "av1-odd.mkv": "{ODD} {AV1}",
    "av1-grain.mkv": "{M} -pix_fmt yuv420p10le -c:v libsvtav1 -preset 10 -crf 35 -svtav1-params film-grain=10",
    "av1-hdr.mkv": "{V} {AV1} -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc",
    "vp9.webm": "{V} {A} {VP9} -c:a libopus",
    "vp9-vorbis.webm": "{V} {A} {VP9} -c:a vorbis -strict -2",
    "vp9.mkv": "{V} {A} {VP9} -c:a libopus",
    "vp9.mp4": "{V} {A} {VP9} {AAC}",
    "vp9-10.webm": "{V} -pix_fmt yuv420p10le -c:v libvpx-vp9 -profile:v 2 -b:v 600k -deadline realtime -cpu-used 8",
    "vp9-444.webm": "{V} -pix_fmt yuv444p -c:v libvpx-vp9 -b:v 600k -deadline realtime -cpu-used 8",
    "vp9-odd.webm": "{ODD} -vf crop=321:181:0:0:exact=1 {VP9}",
    "vp9-tiny.webm": "{TINY} {VP9}",
    "vp9-altref.webm": "{M} -pix_fmt yuv420p -c:v libvpx-vp9 -b:v 800k -deadline good -cpu-used 5 -auto-alt-ref 1 -lag-in-frames 16 -g 48",
    # MPEG-1, MPEG-2, MPEG-4 Part 2 and Windows Media.
    "mpeg2.mpg": "{V29} {A} {MP2V} -c:a ac3 -f vob",
    "mpeg2-mp2.mpg": "{VSD} {A} {MP2V} -c:a mp2 -b:a 192k -f vob",
    "mpeg2.ts": "{VSD} {A} {MP2V} -c:a mp2 -b:a 192k",
    "mpeg2.mkv": "{VSD} {A} {MP2V} -c:a ac3",
    "mpeg2-interlaced.ts": "{VSD} {A} -vf interlace {MP2V} -flags +ildct+ilme -c:a ac3",
    "mpeg2-interlaced.mpg": "{V29} {A} -vf interlace {MP2V} -flags +ildct+ilme -c:a ac3 -f vob",
    "mpeg2-dar.mpg": "{VSD} {A} -vf setdar=16/9 {MP2V} -c:a ac3 -f vob",
    "mpeg2-422.ts": "{VSD} -pix_fmt yuv422p -c:v mpeg2video -b:v 5M",
    "mpeg2.mp4": "{VSD} {A} {MP2V} {AAC}",
    "mpeg1.mpg": "{V25} {A44} -pix_fmt yuv420p -c:v mpeg1video -b:v 1150k -bf 2 -c:a mp2",
    "mpeg1.ts": "{V25} {A44} -pix_fmt yuv420p -c:v mpeg1video -b:v 1150k -c:a mp2",
    "mpeg4.avi": "{V25} {A} {XVID} -bf 0 -c:a libmp3lame",
    "mpeg4-bframes.avi": "{V25} {A} {XVID} -bf 2 -c:a libmp3lame",
    "mpeg4-qpel.avi": "{M} {A} {XVID} -flags +qpel -bf 2 -c:a ac3",
    "mpeg4-4mv.mkv": "{M} {XVID} -flags +mv4 -trellis 1 -bf 1",
    "mpeg4-mpegq.avi": "{M} {XVID} -mpeg_quant 1",
    "mpeg4-interlaced.avi": "{VSD} -vf interlace {XVID} -flags +ildct+ilme",
    "mpeg4-sar.avi": "{VSD} -vf setsar=16/11 {XVID}",
    "mpeg4.mp4": "{V25} {A} -pix_fmt yuv420p -c:v mpeg4 -q:v 4 -bf 2 {AAC}",
    "mpeg4-tiny.avi": "{TINY} {XVID}",
    "msmpeg4.avi": "{V25} {A} -pix_fmt yuv420p -c:v msmpeg4 -c:a libmp3lame",
    "mjpeg.avi": "{V25} {A} -pix_fmt yuvj420p -c:v mjpeg -c:a pcm_s16le",
    "wmv.wmv": "{V25} {A} -pix_fmt yuv420p -c:v wmv2 -b:v 1M -c:a wmav2",
    # Turned, cropped, and changing pictures.
    "h264-rotated-90.mp4": "-display_rotation 90 -i {out}/h264-plain.mp4 -map 0 -c copy",
    "h264-rotated-180.mp4": "-display_rotation 180 -i {out}/h264-plain.mp4 -map 0 -c copy",
    "h264-rotated-90.mkv": "-display_rotation 90 -i {out}/h264-plain.mp4 -map 0 -c copy",
    "h264-flipped.mov": "-display_hflip -i {out}/h264-plain.mp4 -map 0 -c copy",
    "h264-cropped.mkv": "-i {out}/h264-odd.mkv -map 0 -c copy -bsf:v h264_metadata=crop_left=4:crop_right=6:crop_top=2:crop_bottom=8",
    "hevc-cropped.mkv": "-i {out}/hevc-odd.mkv -map 0 -c copy -bsf:v hevc_metadata=crop_left=4:crop_right=6:crop_top=2:crop_bottom=8",
    "h264-other-size.ts": lavfi("testsrc2=s=480x270:r=24:d=4") + " {A} {X264} {AAC} -output_ts_offset 4",
    "h264-size-changes.ts": "@join h264-plain.ts h264-other-size.ts",
    "h264-joined.ts": "@join h264-plain.ts h264-plain.ts",
    # Edit lists.
    "h264-edit-cut.mp4": "-ss 1.3 -i {out}/h264-plain.mp4 -map 0 -c copy",
    "h264-edit-cut.mkv": "-ss 1.3 -i {out}/h264-plain.mkv -map 0 -c copy",
    "h264-from-mkv.mp4": "-i {out}/h264-plain.mkv -map 0 -c copy",
    # Broken.
    "h264-cut.mkv": "@cut h264-plain.mkv 0.6",
    "h264-cut.ts": "@cut h264-plain.ts 0.6",
    "h264-cut.mp4": "@cut h264-faststart.mp4 0.6",
    "h264-cut-fragmented.mp4": "@cut h264-fragmented.mp4 0.6",
    "mpeg4-cut.avi": "@cut mpeg4.avi 0.6",
    "mpeg2-cut.mpg": "@cut mpeg2.mpg 0.6",
    "h264-damaged.mkv": "@damage h264-plain.mkv",
    "h264-damaged.ts": "@damage h264-plain.ts",
    "h264-damaged.mp4": "@damage h264-faststart.mp4",
    "hevc-damaged.mkv": "@damage hevc-plain.mkv",
    "mpeg2-damaged.ts": "@damage mpeg2.ts",
}

SOUND = {
    "aac-stereo.m4a": "{A44} {AAC}",
    "aac-mono.m4a": "{A1} -c:a aac -aac_pns 0",
    "aac-5.1.m4a": "{A6} -c:a aac -aac_pns 0 -b:a 384k",
    "aac-7.1.m4a": "{A8} -c:a aac -aac_pns 0 -b:a 512k",
    "aac-5.1.mkv": "{A6} -c:a aac -aac_pns 0 -b:a 384k",
    "aac-22050.m4a": "{A22} -c:a aac -aac_pns 0",
    "aac-11025.m4a": "{A11} -c:a aac -aac_pns 0",
    "aac-96000.m4a": "{A96} -c:a aac -aac_pns 0",
    "aac-adts.aac": "{A44} {AAC}",
    "aac-latm.ts": "{A} {AAC} -mpegts_flags +latm",
    "aac-quad.m4a": "{A4} -c:a aac -aac_pns 0",
    "aac-6.1.m4a": "{A7} -c:a aac -aac_pns 0",
    "aac-noise-bands.m4a": "{A} -c:a aac",
    "heaac.m4a": "{A44} -c:a aac_at -profile:a 4 -b:a 64k",
    "heaac.mkv": "{A44} -c:a aac_at -profile:a 4 -b:a 64k",
    "heaac.ts": "{A44} -c:a aac_at -profile:a 4 -b:a 64k",
    "heaacv2.m4a": "{A44} -c:a aac_at -profile:a 28 -b:a 32k",
    "heaacv2.mkv": "{A44} -c:a aac_at -profile:a 28 -b:a 32k",
    "ac3-stereo.mkv": "{A} -c:a ac3 -b:a 192k",
    "ac3-mono.ac3": "{A1} -c:a ac3 -b:a 96k",
    "ac3-5.1.ts": "{A6} -c:a ac3 -b:a 448k",
    "ac3-44100.mkv": "{A44} -c:a ac3",
    "ac3-32000.mkv": "{A32} -c:a ac3",
    "ac3-quad.mkv": "{A4} -c:a ac3",
    "ac3-5.1.mp4": "{A6} -c:a ac3",
    "eac3-stereo.mkv": "{A} -c:a eac3",
    "eac3-5.1.mp4": "{A6} -c:a eac3 -b:a 640k",
    "eac3-5.1.ts": "{A6} -c:a eac3 -b:a 640k",
    "eac3-raw.eac3": "{A6} -c:a eac3",
    "dts-5.1.mkv": "{A6} -c:a dca -strict -2 -b:a 1509k",
    "dts-stereo.ts": "{A} -c:a dca -strict -2 -b:a 768k",
    "dts-raw.dts": "{A6} -c:a dca -strict -2 -b:a 1509k",
    "dts.mp4": "{A} -c:a dca -strict -2",
    "truehd-5.1.mkv": "{A6} -c:a truehd -strict -2",
    "truehd-stereo-96k.mkv": "{A96} -c:a truehd -strict -2",
    "truehd-raw.thd": "{A6} -c:a truehd -strict -2",
    "truehd.m2ts": "{A6} -c:a truehd -strict -2",
    "mlp.mkv": "{A} -c:a mlp -strict -2",
    "flac-16.flac": "{A44} -sample_fmt s16 -c:a flac",
    "flac-24-96k.flac": "{A96} -sample_fmt s32 -c:a flac",
    "flac-7.1.mkv": "{A8} -c:a flac",
    "flac-192k.mka": "{A192} -sample_fmt s32 -c:a flac",
    "flac.ogg": "{A} -c:a flac",
    "flac.mp4": "{A} -c:a flac -strict -2",
    "alac-16.m4a": "{A44} -sample_fmt s16p -c:a alac",
    "alac-24.m4a": "{A96} -sample_fmt s32p -c:a alac",
    "alac-5.1.m4a": "{A6} -c:a alac",
    "alac.mkv": "{A} -c:a alac",
    "opus-stereo.opus": "{A} -c:a libopus",
    "opus-mono.opus": "{A1} -c:a libopus -b:a 24k",
    "opus-5.1.mkv": "{A6} -c:a libopus -b:a 256k",
    "opus-7.1.webm": "{A8} -c:a libopus -b:a 450k -mapping_family 1",
    "opus.mp4": "{A} -c:a libopus",
    "opus.ts": "{A} -c:a libopus",
    "opus-voip.ogg": "{A1} -c:a libopus -application voip -b:a 12k -frame_duration 60",
    "vorbis.ogg": "{A44} -c:a vorbis -strict -2",
    "vorbis.mkv": "{A44} -c:a vorbis -strict -2",
    "mp3-cbr.mp3": "{A44} -c:a libmp3lame -b:a 192k",
    "mp3-vbr.mp3": "{A44} -c:a libmp3lame -q:a 4",
    "mp3-no-xing.mp3": "{A44} -c:a libmp3lame -write_xing 0 -id3v2_version 0",
    "mp3-mono-22050.mp3": "{A22} -ac 1 -c:a libmp3lame",
    "mp3-11025.mp3": "{A11} -c:a libmp3lame",
    "mp3.mkv": "{A} -c:a libmp3lame",
    "mp3.mp4": "{A} -c:a libmp3lame",
    "mp2.mp2": "{A} -c:a mp2",
    "pcm-s16.wav": "{A44} -c:a pcm_s16le",
    "pcm-s24.wav": "{A96} -c:a pcm_s24le",
    "pcm-s32.wav": "{A} -c:a pcm_s32le",
    "pcm-f32.wav": "{A} -c:a pcm_f32le",
    "pcm-f64.wav": "{A} -c:a pcm_f64le",
    "pcm-u8.wav": "{A44} -c:a pcm_u8",
    "pcm-5.1.wav": "{A6} -c:a pcm_s24le",
    "pcm-alaw.wav": "{A11} -c:a pcm_alaw",
    "pcm-mulaw.wav": "{A11} -c:a pcm_mulaw",
    "pcm-s16be.aiff": "{A44} -c:a pcm_s16be",
    "pcm-s24be.mov": "{A6} -c:a pcm_s24be",
    "pcm-s24.mkv": "{A6} -c:a pcm_s24le",
    "pcm-f32.mkv": "{A} -c:a pcm_f32le",
    "pcm-bluray.m2ts": "{A6} -c:a pcm_bluray",
    "pcm-dvd.mpg": "{A} -c:a pcm_dvd -f vob",
    "adpcm.wav": "{A44} -c:a adpcm_ima_wav",
    "wavpack.wv": "{A44} -c:a wavpack",
    "wavpack-5.1.mkv": "{A6} -c:a wavpack",
    "wma.wma": "{A44} -c:a wmav2 -b:a 128k",
    "mp3-cut.mp3": "@cut mp3-cbr.mp3 0.6",
    "flac-cut.flac": "@cut flac-16.flac 0.6",
    "wav-cut.wav": "@cut pcm-s16.wav 0.6",
    "aac-damaged.aac": "@damage aac-adts.aac",
    "mp3-damaged.mp3": "@damage mp3-cbr.mp3",
    "flac-damaged.flac": "@damage flac-16.flac",
}

TEXT = {
    "text-srt.mkv": "{V} {A} -i {out}/lines.srt -map 0 -map 1 -map 2 {X264} {AAC} -c:s srt",
    "text-ass.mkv": "{V} {A} -i {out}/lines.ass -map 0 -map 1 -map 2 {X264} {AAC} -c:s copy",
    "text-webvtt.mkv": "{V} -i {out}/lines.vtt -map 0 -map 1 {X264} -c:s copy",
    "text-mov.mp4": "{V} {A} -i {out}/lines.srt -map 0 -map 1 -map 2 {X264} {AAC} -c:s mov_text",
    "text-late-start.mkv": "{V} -i {out}/lines.srt -map 0 -map 1 {X264} -c:s srt -output_ts_offset 5",
    "text-mov-edit.mp4": "-ss 1.3 -i {out}/text-mov.mp4 -map 0 -c copy",
    "text-pgs.mkv": "{V} -i {subs}/pgs.sup -map 0 -map 1 {X264} -c:s copy",
    "text-pgs.m2ts": "{V} -i {subs}/pgs.sup -map 0 -map 1 {X264} -c:s copy",
    "text-dvb.ts": "{V} -i {subs}/dvb.mkv -map 0 -map 1 {X264} -c:s copy",
    "text-vobsub.mkv": "{V} -i {subs}/vobsub.mkv -map 0 -map 1 {X264} -c:s copy",
    "text-vobsub-from-pgs.mkv": "-i {subs}/pgs.sup -c:s dvdsub",
    "tracks.mkv": "{V} {A} {A6} {A1} -i {out}/lines.srt -i {out}/lines.ass -i {out}/chapters.txt "
                  "-map 0 -map 1 -map 2 -map 3 -map 4 -map 5 -map_metadata 6 -map_chapters 6 {X264} -c:a:0 aac -aac_pns 0 -c:a:1 ac3 "
                  "-c:a:2 libopus -c:s:0 srt -c:s:1 ass -metadata:s:a:0 language=eng -metadata:s:a:1 language=fre "
                  "-metadata:s:a:1 title=Surround -metadata:s:a:2 language=ger -metadata:s:a:2 title=Commentary "
                  "-metadata:s:s:0 language=eng -metadata:s:s:1 language=jpn -disposition:a:0 0 -disposition:a:1 default "
                  "-disposition:a:2 comment -disposition:s:0 forced -disposition:s:1 hearing_impaired "
                  "-attach {font} -metadata:s:t mimetype=font/ttf",
    "tracks.mp4": "{V} {A} {A6} -i {out}/lines.srt -i {out}/chapters.txt -map 0 -map 1 -map 2 -map 3 "
                  "-map_metadata 4 -map_chapters 4 {X264} -c:a:0 aac -aac_pns 0 -c:a:1 ac3 -c:s mov_text -metadata:s:a:0 language=eng "
                  "-metadata:s:a:1 language=fre -metadata:s:s:0 language=spa -disposition:a:0 0 "
                  "-disposition:a:1 default -disposition:s:0 forced",
    "tracks.ts": "{V} {A} {A6} -map 0 -map 1 -map 2 {X264} -c:a:0 aac -aac_pns 0 -c:a:1 ac3 -metadata:s:a:0 language=eng "
                 "-metadata:s:a:1 language=fre -disposition:a:1 visual_impaired",
    "two-videos.mkv": "{V} {V25} {A} -map 0 -map 1 -map 2 {X264} {AAC}",
    "audio-first.mkv": "{A} {V} -map 0 -map 1 {X264} {AAC}",
    "tags.mp3": "{A44} -i {out}/chapters.txt -map_metadata 1 -map_chapters 1 -c:a libmp3lame",
    "tags.flac": "{A44} -i {out}/chapters.txt -map_metadata 1 -map_chapters 1 -c:a flac",
    "tags.m4a": "{A44} -i {out}/chapters.txt -map_metadata 1 -map_chapters 1 {AAC}",
    "tags.opus": "{A} -i {out}/chapters.txt -map_metadata 1 -map_chapters 1 -c:a libopus",
    "tags.ogg": "{A44} -i {out}/chapters.txt -map_metadata 1 -map_chapters 1 -c:a vorbis -strict -2",
    "tags.webm": "{V} {A} -i {out}/chapters.txt -map_metadata 2 -map_chapters 2 {VP9} -c:a libopus",
    "cover.mp3": "{A44} -i {out}/cover.png -map 0 -map 1 -c:a libmp3lame -c:v copy -disposition:v attached_pic",
    "cover.m4a": "{A44} -i {out}/cover.png -map 0 -map 1 {AAC} -c:v copy -disposition:v attached_pic",
    "cover.flac": "{A44} -i {out}/cover.png -map 0 -map 1 -c:a flac -c:v copy -disposition:v attached_pic",
}


# Four seconds of a film, cut without encoding from `compare_files.py`'s clips where `--film` says
# they are: real pictures and 5.1 sound beside the synthetic ones above.
FILM = {
    f"film-{name}": f"-ss 10 -i {{film}}/{name} -t 4 -map 0 -c copy"
    for name in ("h264.mkv", "h264.mp4", "h264.ts", "h264.m2ts", "h264-10.mkv", "hevc.mkv", "hevc.mp4", "hevc-10.mkv",
                 "hdr10.mkv", "av1.mkv", "vp9.webm", "mpeg2.ts", "mpeg2.mpg", "mpeg4.avi", "sound-ac3.mka",
                 "sound-eac3.mka", "sound-dts.mka", "sound-truehd.mka", "music.mp3", "music.flac", "music.opus",
                 "music-aac.m4a", "music-alac.m4a", "music.wav")
}


def groups(film=None):
    return {"video": VIDEO, "sound": SOUND, "text": TEXT, **({"film": FILM} if film else {})}


def write_text(out):
    """The subtitle files, chapters and tags the recipes read."""
    lines = [(0.2, 0.9, "First <i>line</i>"), (1.0, 1.8, "Second line\nin two rows"),
             (1.5, 2.5, "Shown over the one before"), (3.0, 3.75, "Ünïcödé — {\\an8}top")]

    def clock(seconds, mark, digits=3):
        whole = round(seconds * 1000)
        part = whole % 1000 // (1 if digits == 3 else 10)
        return f"{whole // 3600000:02}:{whole // 60000 % 60:02}:{whole // 1000 % 60:02}{mark}{part:0{digits}}"

    (out / "lines.srt").write_text("".join(
        f"{n}\n{clock(a, ',')} --> {clock(b, ',')}\n{text}\n\n"
        for n, (a, b, text) in enumerate(lines, 1)))
    (out / "lines.vtt").write_text("WEBVTT\n\n" + "".join(
        f"{clock(a, '.')} --> {clock(b, '.')}\n{text.replace(chr(92) + 'an8', '')}\n\n"
        for a, b, text in lines))
    (out / "lines.ass").write_text(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour,"
        " Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline,"
        " Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Noto Sans,24,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,"
        "1,2,1,2,10,10,10,1\n\n[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        + "".join(f"Dialogue: 0,{clock(a, '.', 2)[1:]},{clock(b, '.', 2)[1:]},Default,,0,0,0,,"
                  + text.replace("\n", "\\N").replace("<i>", "{\\i1}").replace("</i>", "{\\i0}") + "\n"
                  for a, b, text in lines))
    (out / "chapters.txt").write_text(
        ";FFMETADATA1\ntitle=A Title\nartist=An Artist\nalbum=An Album\nalbum_artist=Others\n"
        "genre=Folk\ndate=1999\ntrack=3/12\ndisc=1/2\ncomposer=A Composer\ncomment=Ünïcödé\\; text\n"
        + "".join(f"[CHAPTER]\nTIMEBASE=1/1000\nSTART={a}\nEND={b}\ntitle={t}\n"
                  for a, b, t in ((0, 1500, "Opening"), (1500, 2750, "Middle"), (2750, 4000, "End"))))


def special(words, out, target):
    """Files ffmpeg doesn't make itself: joined, cut short, damaged."""
    kind, *names = words
    data = (out / names[0]).read_bytes()
    if kind == "@join":
        data += (out / names[1]).read_bytes()
    elif kind == "@cut":
        data = data[:int(len(data) * float(names[1]))]
    elif kind == "@damage":
        # Six places of 24 bytes in the second half, always the same ones.
        chosen, data = random.Random(names[0]), bytearray(data)
        for _ in range(6):
            at = chosen.randrange(len(data) // 2, len(data) * 9 // 10)
            data[at:at + 24] = chosen.randbytes(24)
    target.write_bytes(data)


def make(name, recipe, ffmpeg, out, film):
    """Writes a variant unless it's there. Gives why it couldn't be, or None."""
    target = out / name
    if target.exists():
        return None
    if recipe.startswith("@"):
        try:
            return special(recipe.split(), out, target)
        except OSError as error:
            return str(error)
    fields = {**SOURCES, "out": out, "subs": SUBTITLES, "font": FONT, "film": film}
    words = shlex.split(recipe.format(**fields))
    part = out / f"making-{name}"
    form = ["-f", "mpegts", "-mpegts_m2ts_mode", "1"] if name.endswith(".m2ts") else []
    done = subprocess.run([ffmpeg, "-nostdin", "-v", "error", "-y", *words, *form, str(part)],
                          capture_output=True, text=True)
    if done.returncode:
        part.unlink(missing_ok=True)
        return (done.stderr.strip().splitlines() or ["no reason given"])[0][:200]
    part.rename(target)
    return None


def prepare(ffmpeg, out, workers, film=None):
    """Makes every file that isn't there, those made from others last, and names what can't be."""
    write_text(out)
    if not (out / "cover.png").exists():
        subprocess.run([ffmpeg, "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x64:d=1", "-frames:v", "1",
                        str(out / "cover.png")], check=True)
    every = {name: recipe for group in groups(film).values() for name, recipe in group.items()}
    waves = ([], [], [])
    for name, recipe in every.items():
        waves[2 if recipe.startswith("@") else 1 if "-i {out}/h" in recipe or "{out}/text" in recipe else 0].append(name)
    for wave in waves:
        with ThreadPoolExecutor(workers) as pool:
            for name, why in zip(wave, pool.map(lambda n: make(n, every[n], ffmpeg, out, film), wave)):
                if why:
                    print(f"left out {name}: {why}")
