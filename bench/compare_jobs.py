"""The jobs `compare.py` runs: Pieria's command, the ffmpeg command a media server uses for the
same work, and how to tell that Pieria's answer is right. `Tools` says where the programs are."""
import dataclasses
import json
from pathlib import Path
import subprocess

import compare_checks as check

SEGMENT_NS = 6_000_000_000


@dataclasses.dataclass
class Tools:
    ours: str
    ffmpeg: str
    ffprobe: str
    files: Path
    gpu: str = "none"
    render_node: str = "/dev/dri/renderD128"
    # What Pieria's bit rate is multiplied by, so that both sides spend the same bits.
    bits: float = 1.0
    vmaf: bool = False
    # What ffmpeg's SVT-AV1 is given in -svtav1-params, if anything.
    svt_params: str = ""

    def read(self, *args):
        done = subprocess.run([str(a) for a in args], capture_output=True, check=True)
        return done.stdout

    def report(self, path):
        return json.loads(self.read(self.ours, "probe", path))

    def starts(self, path, exact):
        """Where the segments of `path` start: at keyframes about six seconds apart, or, for
        video encoded again, each six seconds."""
        if not exact:
            # The sound may run on past the last picture, and a segment needs a picture.
            length = self.report(path)["duration_ns"] - 100_000_000
            return [n * SEGMENT_NS for n in range(max(1, (length - 1) // SEGMENT_NS + 1))]
        found = []
        for key in json.loads(self.read(self.ours, "keyframes", path))["keyframes"]:
            if not found or key["pts_ns"] >= found[-1] + SEGMENT_NS:
                found.append(key["pts_ns"])
        return found


@dataclasses.dataclass
class Job:
    group: str
    name: str
    file: str
    # Each takes the tools and a folder for the output, and gives the commands to run in turn.
    ours: object
    theirs: object
    check: object
    segments: bool = False
    match_bits: bool = False
    together: int = 1
    uses_gpu: bool = False

    @property
    def key(self):
        return f"{self.group}: {self.name}"


def nullable(command):
    return ["-nostdin", "-hide_banner", "-nostats", *command]


def reading():
    """What a scan asks of every file."""
    for file in ("h264.mkv", "h264.mp4", "h264.ts", "h264.m2ts", "mpeg2.mpg", "mpeg4.avi",
                 "vp9.webm", "music.flac", "music.mp3", "music-aac.m4a", "music.opus",
                 "music.wav", "wmv.wmv", "mpeg1.mpg", "damaged.mkv", "damaged.ts",
                 "cut-short.mkv", "film"):
        yield Job("probe", file, file,
                  lambda t, out, f=file: [[t.ours, "probe", t.files / f]],
                  lambda t, out, f=file: [[t.ffprobe, "-v", "error", "-print_format", "json",
                                           "-show_format", "-show_streams", "-show_chapters",
                                           t.files / f]],
                  check.probe)

    def intervals(t, file):
        found = json.loads(t.read(t.ffprobe, "-v", "error", "-show_entries",
                                  "format=start_time,duration", "-of", "json", t.files / file))
        start = float(found["format"].get("start_time") or 0)
        length = float(found["format"]["duration"])
        return ",".join(f"{start + n * 6:.6f}%+#1" for n in range(int(-(-length // 6))))

    for file in ("h264.mkv", "h264.mp4", "h264.ts", "hevc.mkv", "film"):
        yield Job("keyframes", file, file,
                  lambda t, out, f=file: [[t.ours, "keyframes", t.files / f]],
                  lambda t, out, f=file: [
                      [t.ffprobe, "-v", "error", "-show_entries",
                       "format=start_time:stream=index,has_b_frames,avg_frame_rate", "-of",
                       "json", t.files / f],
                      [t.ffprobe, "-v", "error", "-select_streams", "0", "-read_intervals",
                       intervals(t, f), "-show_entries", "packet=pts_time,dts_time,flags", "-of",
                       "csv=p=0", t.files / f]],
                  check.keyframes)


def text():
    for kind, stream in (("webvtt", 2), ("ass", 3)):
        yield Job("subtitles", f"to {kind}", "subs.mkv",
                  lambda t, out, k=kind, s=stream: [
                      [t.ours, "subtitles", t.files / "subs.mkv", s, "--to", k]],
                  lambda t, out, k=kind, s=stream: [
                      [t.ffmpeg, "-hide_banner", "-nostdin", "-v", "error", "-i",
                       t.files / "subs.mkv", "-map", f"0:{s}", "-c:s", k, "-f", k, "pipe:1"]],
                  check.cues)
    yield Job("subtitles", "attached fonts", "subs.mkv",
              lambda t, out: [[t.ours, "fonts", t.files / "subs.mkv", out]],
              lambda t, out: [[t.ffmpeg, "-v", "error", "-y", "-dump_attachment:4", out / "font4",
                               "-i", t.files / "subs.mkv", "-t", "0", "-f", "null", "-"]],
              check.same_file("font4"))


def sound():
    level = "loudnorm=print_format=json"
    for file in ("music.flac", "music-aac.m4a", "music.mp3", "sound-ac3.mka", "sound-truehd.mka"):
        yield Job("loudness", file, file,
                  lambda t, out, f=file: [[t.ours, "loudness", t.files / f]],
                  lambda t, out, f=file: [
                      [t.ffmpeg, *nullable(["-v", "info", "-i", t.files / f, "-vn", "-map",
                                            "0:a:0", "-af", level, "-f", "null", "-"])]],
                  check.loudness)
    yield Job("sound", "analysis: samples and loudness", "music.flac",
              lambda t, out: [[t.ours, "pcm", t.files / "music.flac", "--format", "f32le",
                               "--loudness"]],
              lambda t, out: [
                  [t.ffmpeg, *nullable(["-v", "info", "-i", t.files / "music.flac", "-vn",
                                        "-filter_complex", "[0:a:0]asplit=2[raw][loud];"
                                        f"[loud]{level}[measured]", "-map", "[raw]", "-f",
                                        "f32le", "pipe:1", "-map", "[measured]", "-f", "null",
                                        "-"])]],
              check.samples(exact=True))
    yield Job("sound", "fingerprint window", "film",
              lambda t, out: [[t.ours, "pcm", t.files / "film", "--from", "0", "--duration", "220",
                               "--channels", "1", "--rate", "8000", "--format", "s16le"]],
              lambda t, out: [
                  [t.ffmpeg, *nullable(["-v", "error", "-ss", "0", "-t", "220", "-i",
                                        t.files / "film", "-map", "0:a:0", "-vn", "-sn", "-dn",
                                        "-ac", "1", "-ar", "8000", "-f", "s16le", "pipe:1"])]],
              # Pieria's resampler is its own, with a longer filter (docs/decisions/resampling.md).
              check.samples(exact=False, apart=30))
    for file in ("music.flac", "music-alac.m4a", "music.wav", "music.wv", "music-aac.m4a",
                 "music.mp3", "music.opus", "music.ogg", "sound-ac3.mka", "sound-eac3.mka",
                 "sound-dts.mka", "sound-truehd.mka"):
        lossless = file.split(".")[0] in ("music-alac", "sound-truehd") or file in (
            "music.flac", "music.wav", "music.wv")
        yield Job("decode sound", file, file,
                  lambda t, out, f=file: [[t.ours, "pcm", t.files / f, "--format", "f32le"]],
                  lambda t, out, f=file: [
                      [t.ffmpeg, *nullable(["-v", "error", "-i", t.files / f, "-map", "0:a:0",
                                            "-f", "f32le", "pipe:1"])]],
                  # AC-3 fills bands with noise of the decoder's own choice.
                  check.samples(exact=lossless, apart=35 if "ac3" in file else 60))
    encoders = {"alac": ("m4a", "alac", "ipod", None), "flac": ("flac", "flac", "flac", None),
                "aac": ("m4a", "aac", "ipod", 256), "opus": ("opus", "libopus", "ogg", 160),
                "mp3": ("mp3", "libmp3lame", "mp3", 320)}
    for to, (ending, codec, muxer, kbps) in encoders.items():
        yield Job("convert music", f"to {to}", "music.flac",
                  lambda t, out, to=to, e=ending, k=kbps: [
                      [t.ours, "convert", t.files / "music.flac", out / f"x.{e}", "--to", to,
                       "--copy-tags", *(["--bitrate", k] if k else [])]],
                  lambda t, out, e=ending, c=codec, m=muxer, k=kbps: [
                      [t.ffmpeg, *nullable(["-v", "error", "-y", "-i", t.files / "music.flac",
                                            "-map", "0:a:0", "-map_metadata", "0", "-c:a", c,
                                            *(["-b:a", f"{k}k"] if k else []),
                                            *(["-movflags", "+faststart"] if m == "ipod" else []),
                                            "-f", m, out / f"x.{e}"])]],
                  check.converted(f"x.{ending}", lossless=kbps is None))


def stills():
    for file in ("h264.mkv", "h264-10.mkv", "hevc.mkv", "hevc-10.mkv", "av1.mkv", "mpeg2.ts",
                 "mpeg2.mpg", "vp9.webm", "vp8.webm", "mpeg4.avi"):
        def height(t, f=file):
            video = t.report(t.files / f)["streams"][0]["details"]
            shape = video.get("sample_aspect_ratio") or [1, 1]
            wide = video["width"] * (shape[0] / shape[1] if f.endswith(".mpg") else 1)
            return round(320 * video["height"] / wide / 2) * 2
        yield Job("seek previews", file, file,
                  lambda t, out, f=file, h=height: [
                      [t.ours, "trickplay", t.files / f, out, "--width", 320, "--height", h(t),
                       "--api", "cpu"]],
                  lambda t, out, f=file, h=height: [
                      [t.ffmpeg, "-hide_banner", "-nostdin", "-v", "info", "-skip_frame", "nokey",
                       "-i", t.files / f, "-map", "0:v:0", "-an", "-sn", "-dn", "-vf",
                       "select='isnan(prev_selected_t)+gte(t-prev_selected_t,10)',"
                       f"scale=320:{h(t)},showinfo,tile=10x10", "-fps_mode", "vfr", "-q:v", "5",
                       "-start_number", "0", "-f", "image2", out / "%d.jpg"]],
                  check.previews)
    for file in ("h264.mkv", "h264-10.mkv", "hevc.mkv", "av1.mkv", "mpeg2.ts", "vp9.webm",
                 "vp8.webm"):
        yield Job("credits search", file, file,
                  lambda t, out, f=file: [[t.ours, "black-frames", t.files / f, "--api", "cpu"]],
                  lambda t, out, f=file: [
                      [t.ffmpeg, *nullable(["-loglevel", "info", "-i", t.files / f, "-map",
                                            "0:v:0", "-an", "-sn", "-dn", "-vf",
                                            "fps=1,scale=160:-2,format=gray,"
                                            "blackframe=amount=0:threshold=32", "-f", "null",
                                            "-"])]],
                  check.black)


def pictures():
    """Every picture decoded on the processor and thrown away."""
    for file in ("h264.mkv", "h264-10.mkv", "hevc.mkv", "hevc-10.mkv", "av1.mkv", "vp9.webm",
                 "vp8.webm"):
        yield Job("decode video", file, file,
                  lambda t, out, f=file: [[t.ours, "gpu-decode", t.files / f, "-o", "/dev/null",
                                           "--api", "cpu"]],
                  lambda t, out, f=file: [
                      [t.ffmpeg, *nullable(["-v", "error", "-y", "-i", t.files / f, "-map",
                                            "0:v:0", "-f", "rawvideo", "/dev/null"])]],
                  check.frames)


def hls(out, kind="mpegts", ending="ts"):
    fmp4 = ["-hls_fmp4_init_filename", "init.mp4"] if kind == "fmp4" else []
    return ["-avoid_negative_ts", "disabled", "-f", "hls", "-hls_list_size", "0",
            "-hls_segment_type", kind, *fmp4, "-hls_segment_filename", out / f"seg%d.{ending}",
            out / "ffmpeg.m3u8"]


def copying():
    """Video kept as it is, in segments."""
    cases = (("H.264, sound to AAC", "h264.mkv", "ts", ["-ac", "2", "-c:a", "aac", "-b:a", "192k"],
              ["--audio-codec", "aac", "--channels", "2"]),
             ("H.264, sound kept", "h264.mp4", "ts", ["-c:a", "copy"], []),
             ("H.265, sound kept", "hevc.mkv", "fmp4",
              ["-c:a", "copy", "-output_ts_offset", "10"], ["--offset-ms", "10000"]),
             ("H.264 in a transport stream", "h264.ts", "ts", ["-c:a", "copy"], []),
             ("H.264, a file cut short", "cut-short.mkv", "ts", ["-c:a", "copy"], []),
             ("a whole film", "film", "ts", ["-c:a", "copy"], []))
    for name, file, kind, theirs, ours in cases:
        def our(t, out, f=file, k=kind, extra=ours):
            starts = ",".join(str(s) for s in t.starts(t.files / f, exact=True))
            return [[t.ours, "remux", t.files / f, out, "--video", 0, "--audio", 1, "--starts",
                     starts, "--format", k, *extra]]

        def their(t, out, f=file, k=kind, extra=theirs):
            keep = (["-tag:v", "hvc1", "-strict", "unofficial"] if k == "fmp4"
                    else ["-bsf:v", "h264_mp4toannexb,dump_extra=freq=keyframe"])
            return [[t.ffmpeg, *nullable(["-v", "error", "-y", "-copyts", "-i", t.files / f,
                                          "-map", "0:0", "-map", "0:1", "-c:v", "copy", *keep,
                                          *extra, "-hls_time", "0.001",
                                          *(hls(out) if k == "ts" else hls(out, "fmp4", "m4s"))])]]
        yield Job("copy video", name, file, our, their, check.copied, segments=True)


def every_job():
    import compare_transcodes
    for group in (reading, text, sound, stills, pictures, copying,
                  compare_transcodes.on_the_processor, compare_transcodes.on_a_gpu):
        yield from group()
