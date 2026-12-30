"""The differences from ffmpeg that are explained, each with where: a decision or an observation
in `docs/`. A difference counts as explained where the variant, the job and what was said all
match."""
import fnmatch
import re

DECISIONS, SEEN = "docs/decisions/", "docs/observations/"
# What this comparison found, where no other page records it.
HERE = "docs/benchmarks/2026-12-29-correctness.md"
# Their second channel differs, so whatever is made from their sound does too.
VORBIS = ("vorbis.*", "tags.ogg", "vp9-vorbis.webm")
# MP4 files with something cut from their start without encoding.
CUT = ("film-h264.mp4", "film-hevc.mp4", "h264-edit-cut.mp4", "h264-negative.mp4", "text-mov-edit.mp4")

# Variant and job as shell patterns, what was said as a regular expression, and where it's explained.
KNOWN = [
    # Decoding.
    ("*mpeg[12]*", "decode", r"PSNR (8[5-9]|9\d|1\d\d) dB", DECISIONS + "mpeg2-idct.md"),
    *((name, job, r"dB (from the source|apart|at best)", SEEN + "vorbis-decoding.md")
      for name in VORBIS for job in ("convert*", "*sound*")),
    ("aac-noise-bands.m4a", "*", r"dB (from the source|apart|at best)", DECISIONS + "aac-decoder.md"),
    ("film-h264.*", "*sound*", r"dB (apart|at best)", DECISIONS + "aac-decoder.md"),
    ("film-music.opus", "*sound*", r"dB (apart|at best)", SEEN + "opus-decoding.md"),
    ("film-vp9.webm", "*sound*", r"dB (apart|at best)", SEEN + "opus-decoding.md"),
    ("film-m*[3i]", "*", r"dB (apart|from the source)", HERE),
    ("ac3-quad.mkv", "convert to flac", r"channel_layout quad", DECISIONS + "flac-conversion.md"),
    ("heaac.m4a", "sound from*", r"35 dB at best", HERE),
    ("*.mp4", "decode sound", r"^19(3024|2000) samples, ffmpeg 19(3536|2512)$", SEEN + "audio-decoding.md"),
    ("h264-from-mkv.mp4", "decode sound", ".", HERE),
    ("pcm-dvd.mpg", "*", r"starts (80 samples|at 0\.0)|191986", HERE),
    # What an edit list cuts.
    *((name, "decode", r"pictures, ffmpeg|pictures differ|pictures off", DECISIONS + "gpu-decode-containers.md")
      for name in CUT),
    *((name, "keyframes", r"keyframes", HERE) for name in CUT),
    *((name, "copy to *", r"(pts|dts|duration) differs|packets, ffmpeg", HERE) for name in CUT),
    *((name, "transcode to *", r"^sound starts -0\.054[67]\d* s after the picture, ffmpeg -0\.0213", HERE)
      for name in CUT),
    ("text-mov-edit.mp4", "probe", r"duration 3\.75|bit_rate", HERE),
    ("h264-gap.mkv", "sound from 1.7 s", r"at best", HERE),
    ("heaacv2.m4a", "sound from 1.7 s", r"at best", HERE),
    ("cover.m4a", "copy to Matroska", r"only in ffmpeg's", DECISIONS + "matroska-copy.md"),
    ("film-mpeg2.mpg", "transcode to *", r"^sound starts -1\.02\d* s after the picture, ffmpeg -0\.98", HERE),
    # Files cut short or damaged.
    ("h264-damaged.*", "*", r"pictures differ|^SSIM", HERE),
    ("mpeg2-damaged.ts", "decode", r"pictures differ", HERE),
    ("hevc-damaged.mkv", "*sound*", r"^(111872|30272) samples, ffmpeg (113408|31808)$", HERE),
    ("h264-cut.ts", "decode", r"^1 of \d+ pictures differ", HERE),
    ("h264-cut-fragmented.mp4", "probe", r"duration|bit_rate", HERE),
    ("mpeg4-cut.avi", "transcode*", r"^62 pictures, ffmpeg 63$", HERE),
    ("mpeg2-cut.mpg", "decode", r"PSNR 49 dB", HERE),
    ("mpeg2-cut.mpg", "*sound*", r"^(84480|2880) samples, ffmpeg (86016|4416)$", HERE),
    ("mp3-cut.mp3", "*", r"^(104879|29909|114155) samples, ffmpeg", HERE),
    ("mp3-damaged.mp3", "convert to *", r"from the source, ffmpeg", HERE),
    ("*-cut*.m[kp][v4]", "*", r"status 5: the data ends early", DECISIONS + "files-cut-short.md"),
    ("*-cut*.mp4", "copy*", r"packets, ffmpeg", DECISIONS + "files-cut-short.md"),
    ("flac-*.flac", "*", r"status 5", DECISIONS + "flac-decoder.md"),
    # Conversions.
    ("*ac3*", "convert to mp3", r"^level \+0\.[6-9]\d dB", DECISIONS + "downmix.md"),
    ("*", "convert to mp3", r"^starts at 0|samples, ffmpeg", DECISIONS + "mp3-conversion.md"),
    ("*", "convert to eac3", r"^\d+ samples, ffmpeg", DECISIONS + "ac3-encoder.md"),
    ("*", "convert to opus", r"channel|ffmpeg failed: .*no packets|dB from the source, ffmpeg",
     DECISIONS + "opus-conversion.md"),
    ("*[67].1.*", "convert to aac", r"channel|dB from the source", DECISIONS + "aac-conversion.md"),
    ("*", "convert to flac", r"channel_layout 5\.1\(side\), ffmpeg 5\.1$", DECISIONS + "flac-conversion.md"),
    # Probing and keyframes.
    ("*.mp3", "probe", r"^start 0\.0, ffprobe 0\.\d+$", SEEN + "mp3-gapless.md"),
    ("*.o[gp][gu]*", "probe", r"duration|chapter", SEEN + "ogg-probe.md"),
    ("*wrap*.ts", "*", r"^start|keyframes|differs in", DECISIONS + "keyframes.md"),
    ("h264-fragmented-dash.mp4", "*", r"duration|bit_rate|keyframes|differs in|sound (starts|ends)",
     SEEN + "mp4-fragments.md"),
    ("*.ts", "probe", r"^(0:data )?(duration|bit_rate)", DECISIONS + "probe-report.md"),
    ("mpeg1.*", "probe", r"duration|bit_rate|r_frame_rate", DECISIONS + "probe-report.md"),
    ("truehd.m2ts", "probe", r"duration", SEEN + "ts-durations.md"),
    ("truehd.m2ts", "probe", r"1 streams, ffprobe 2", HERE),
    ("hevc-interlaced.mkv", "probe", r"interlaced True", HERE),
    ("h264-gray.mkv", "probe", r"monochrome", HERE),
    ("h264-size-changes.ts", "probe", r"level 12", HERE),
    ("h264-start-10s.mp4", "probe", r"duration|bit_rate", HERE),
    ("*", "probe", r"data codec|codec (WMV2|0x0161|A_MLP)", HERE),
    ("film-*", "probe", r"sample shape \[1, 1\], ffprobe \[1\d\d\d", HERE),
    ("*", "probe", r"r_frame_rate 23\.8", SEEN + "frame-rates.md"),
    ("film-music.flac", "probe", r"^start", HERE),
    ("dts-raw.dts", "probe", r"duration|bit_rate", SEEN + "stream-durations.md"),
    ("aac-*.aac", "probe", r"duration|bit_rate", SEEN + "stream-durations.md"),
    ("*.avi", "probe", r"codec|bit_rate|duration", DECISIONS + "probe-report.md"),
    ("film-music.wav", "probe", r"^no tag", DECISIONS + "tag-copying.md"),
    # Subtitles.
    ("text-pgs.*", "subtitle pictures", r"\[2\] drawn", DECISIONS + "pgs-subtitles.md"),
    ("text-vobsub.mkv", "subtitle pictures", r"start elsewhere", DECISIONS + "vobsub-subtitles.md"),
    ("text-mov-edit.mp4", "to *", r"lines differ", DECISIONS + "mp4-text.md"),
    ("text-webvtt.mkv", "to WebVTT", r"top", HERE),
    ("*", "to ASS", r": 2 lines differ: -; Script generated by", DECISIONS + "subtitles.md"),
    # Copies and transcodes.
    ("tags.m4a", "copy to Matroska", r"only in Pieria's", HERE),
    ("*", "copy to Matroska", r"(pts|dts|duration) differs in", DECISIONS + "matroska-copy.md"),
    ("h264-bframes.avi", "copy to*", r"ffmpeg failed|differs in", DECISIONS + "avi-copy.md"),
    ("*.avi", "transcode*", r"sound (starts|ends)", HERE),
    ("h264-negative.mkv", "*", r".", HERE),
    ("h264-intra.mkv", "copy to fMP4", r"audio 0: ", HERE),
    ("film-h264.*ts", "copy to fMP4", r"differs in [24] of", HERE),
    ("h264-audio-early.*", "transcode to H.265", r"^sound starts", DECISIONS + "transcode.md"),
    ("*", "transcode to H.264", r"^color_(space|transfer|primaries) None", DECISIONS + "transcode.md"),
]


def explain(variant, job, wrong):
    """What is left unexplained of `wrong`, and the reasons for the rest."""
    left, reasons = [], []
    for said in wrong:
        why = next((k[3] for k in KNOWN if fnmatch.fnmatch(variant, k[0]) and fnmatch.fnmatch(job, k[1])
                    and re.search(k[2], said)), None)
        if why is None:
            left.append(said)
        elif why not in reasons:
            reasons.append(why)
    return left, reasons
