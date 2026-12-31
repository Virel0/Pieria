"""The transcoding jobs of `compare.py`: video decoded, changed and encoded again."""
import compare_checks as check
from compare_jobs import Job, hls, nullable

LOW, HD, FULL = 1_500_000, 3_000_000, 6_000_000
HABLE = ("zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,"
         "zscale=t=bt709:m=bt709:r=tv")
CUDA_TONEMAP = "tonemap_cuda=format=nv12:p=bt709:t=bt709:m=bt709:tonemap=bt2390:peak=100:desat=0"


def ours(file, rate, api, encoder, codec="h264", height=None, seek=0, whole=None, extra=()):
    def build(t, out):
        starts = ",".join(str(s) for s in t.starts(t.files / file, exact=False))
        target = [out / f"whole.{whole}"] if whole else [out]
        shape = ["--format", whole] if whole else ["--starts", starts, "--from", seek, "--format",
                                                    "ts" if codec == "h264" else "fmp4"]
        added = [t.files / e if e in ("lines.srt", "lines.ass") else e for e in extra]
        if codec != "h264" and not whole:
            shape += ["--offset-ms", "10000"]
        return [[t.ours, "transcode", t.files / file, *target, "--video", 0, "--audio", 1,
                 "--audio-codec", "aac", "--channels", 2, *shape, "--codec", codec, "--bitrate",
                 round(rate * t.bits), "--rate-control", "cbr", "--api", api, "--encoder", encoder,
                 *(["--height", height] if height else []), *added]]
    return build


def theirs(file, rate, encoder, before=(), filters=(), seek=0, whole=None, fmp4=False):
    def build(t, out):
        # SVT-AV1 takes no cap beside a rate.
        svt = "libsvtav1" in encoder
        held = [] if svt else ["-maxrate", rate, "-bufsize", 2 * rate]
        steered = ["-svtav1-params", t.svt_params] if svt and t.svt_params else []
        vf = [f.replace("LINES", str(t.files / "lines.ass")) for f in filters]
        given = [b.replace("NODE", t.render_node) for b in before]
        end = (["-movflags", "+faststart", "-f", whole, out / f"whole.{whole}"] if whole else
               ["-hls_time", "6", "-start_number", seek,
                *(["-output_ts_offset", seek * 6] if seek else []),
                *(hls(out, "fmp4", "m4s") if fmp4 else hls(out))])
        return [[t.ffmpeg, *nullable(["-v", "error", "-y", *given,
                                      *(["-ss", seek * 6] if seek else []), "-i", t.files / file,
                                      "-map", "0:v:0", "-map", "0:a:0", "-sn", "-dn",
                                      "-max_muxing_queue_size", "2048",
                                      *(["-vf", ",".join(vf)] if vf else []), *encoder,
                                      *steered, "-b:v", rate, *held, "-force_key_frames",
                                      "expr:gte(t,n_forced*6)", "-c:a", "aac",
                                      "-ac", "2", "-b:a", "192k", *end])]]
    return build


def on_the_processor():
    x264 = ["-c:v", "libx264", "-preset", "veryfast", "-profile:v", "high"]
    flat, small = "format=yuv420p", "scale=-2:720"

    def job(name, file, rate, our=None, their=None, **options):
        our, their = {"codec": "h264", **(our or {})}, their or {}
        return Job("transcode, processor", name, file, ours(file, rate, "cpu", "cpu", **our),
                   theirs(file, rate, their.pop("encoder", x264), **their),
                   check.encoded(scored=options.pop("scored", True)), segments="whole" not in our,
                   match_bits=True, **options)

    for name, file in (("H.264", "h264.mkv"), ("10-bit H.264", "h264-10.mkv"),
                       ("H.265", "hevc.mkv"), ("10-bit H.265", "hevc-10.mkv"), ("AV1", "av1.mkv"),
                       ("MPEG-2", "mpeg2.ts"), ("VP9", "vp9.webm"), ("VP8", "vp8.webm"),
                       ("MPEG-4 Part 2", "mpeg4.avi")):
        yield job(f"{name} to 720 lines", file, HD, {"height": 720}, {"filters": [small, flat]})
    for name, file in (("H.264 in a transport stream", "h264.ts"),
                       ("a damaged transport stream", "damaged.ts"),
                       ("a damaged Matroska file", "damaged.mkv"),
                       ("a Matroska file cut short", "cut-short.mkv")):
        yield job(f"{name}, to 720 lines", file, HD, {"height": 720}, {"filters": [small, flat]},
                  scored=False)
    yield job("H.264 at its own size", "h264.mkv", FULL, {}, {"filters": [flat]})
    yield job("H.264 with subtitles burned in", "h264.mkv", HD,
              {"height": 720, "extra": ("--subtitles", "lines.ass")},
              {"filters": [small, "ass=LINES", flat]}, scored=False)
    yield job("HDR10 to SDR, 720 lines", "hdr10.mkv", HD,
              {"height": 720, "extra": ("--tonemap", "sdr", "--depth", "8")},
              {"filters": [small, HABLE, flat]}, scored=False)
    yield job("the last segment, after a seek", "h264.mkv", HD, {"height": 720, "seek": 4},
              {"filters": [small, flat], "seek": 4}, scored=False)
    yield job("two at once", "h264.mkv", HD, {"height": 720}, {"filters": [small, flat]},
              together=2)
    yield job("one MP4 file", "h264.mkv", HD, {"height": 720, "whole": "mp4"},
              {"filters": [small, flat], "whole": "mp4"})

    def x265(profile="main"):
        return {"fmp4": True, "encoder": ["-c:v", "libx265", "-preset", "veryfast", "-forced-idr",
                                          "1", "-x265-params", "log-level=error", "-tag:v",
                                          "hvc1", "-profile:v", profile]}

    yield job("to H.265", "h264.mkv", HD, {"height": 720, "codec": "h265"},
              {"filters": [small, flat], **x265()})
    yield job("to H.265, 544 lines", "h264.mkv", LOW, {"height": 544, "codec": "h265"},
              {"filters": ["scale=-2:544", flat], **x265()})
    yield job("to H.265 at its own size", "h264.mkv", HD, {"codec": "h265"},
              {"filters": [flat], **x265()})
    yield job("HDR10 to H.265, 544 lines, kept HDR10", "hdr10.mkv", LOW,
              {"height": 544, "codec": "h265"},
              {"filters": ["scale=-2:544", "format=yuv420p10le"], **x265("main10")})

    svt = {"fmp4": True, "encoder": ["-c:v", "libsvtav1", "-preset", "10", "-dolbyvision", "0"]}
    ten = "format=yuv420p10le"
    yield job("to AV1", "h264.mkv", LOW, {"height": 720, "codec": "av1"},
              {"filters": [small, flat], **svt})
    yield job("to AV1 at its own size", "h264.mkv", HD, {"codec": "av1"},
              {"filters": [flat], **svt})
    yield job("10-bit H.265 to AV1", "hevc-10.mkv", LOW, {"height": 720, "codec": "av1"},
              {"filters": [small, ten], **svt})
    yield job("HDR10 to AV1, 544 lines, kept HDR10", "hdr10.mkv", LOW,
              {"height": 544, "codec": "av1"}, {"filters": ["scale=-2:544", ten], **svt})


def on_a_gpu():
    """Both sides on the same GPU: VA-API, or an NVIDIA card with a media server's
    CUDA filters against NVDEC and NVENC, which is what Pieria picks by itself there."""
    chip = ["-init_hw_device", "vaapi=va:NODE", "-filter_hw_device", "va"]
    vaapi = [*chip, "-hwaccel", "vaapi", "-hwaccel_device", "va", "-hwaccel_output_format",
             "vaapi"]
    cuda = ["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]
    sources = (("H.264", "h264.mkv"), ("H.265", "hevc.mkv"), ("10-bit H.265", "hevc-10.mkv"),
               ("AV1", "av1.mkv"), ("MPEG-2", "mpeg2.ts"), ("VP9", "vp9.webm"))
    for card in ("vaapi", "nvidia"):
        api, encoder = ("vaapi", "vaapi") if card == "vaapi" else ("nvdec", "nvenc")
        before = vaapi if card == "vaapi" else cuda
        end = "vaapi" if card == "vaapi" else "nvenc"
        steered = (["-rc_mode", "VBR", "-g", "600"] if card == "vaapi" else
                   ["-preset", "p4", "-forced-idr", "1"])

        def scaled(size=""):
            if card == "nvidia":
                return [f"scale_cuda={size}format=nv12"]
            return ["format=nv12|vaapi", "hwupload", f"scale_vaapi={size}format=nv12"]

        def job(name, file, rate, our, their, codec="h264", **options):
            made = {"h264": "h264", "h265": "hevc"}[codec]
            profile = {"h264": "high", "h265": "main"}[codec]
            scored = options.pop("scored", True)
            return Job(f"transcode, {card}", name, file,
                       ours(file, rate, our.pop("api", api), encoder, codec=codec, **our),
                       theirs(file, rate, ["-c:v", f"{made}_{end}", *steered, "-profile:v", profile,
                                           *(["-tag:v", "hvc1"] if codec == "h265" else [])],
                              before=their.pop("before", before), fmp4=codec == "h265", **their),
                       check.encoded(scored=scored), segments="whole" not in our,
                       match_bits=True, uses_gpu=True, **options)

        for name, file in sources:
            # Named VA-API processes only H.264 and H.265; a host leaves the
            # rest to `auto`.
            named = name.endswith(("H.264", "H.265")) or card == "nvidia"
            yield job(f"{name} to 720 lines", file, HD,
                      {"height": 720, **({} if named else {"api": "auto"})},
                      # The low-power GPU here has no AV1 decoder: the processor hands it frames.
                      {"filters": scaled("w=-2:h=720:"),
                       **({"before": chip} if (card, name) == ("vaapi", "AV1") else {})})
        yield job("H.264 at its own size", "h264.mkv", FULL, {},
                  {"filters": scaled() if card == "vaapi" else []})
        yield job("10-bit H.265 to H.265, own size", "hevc-10.mkv", FULL,
                  {"extra": ("--depth", "8")}, {"filters": scaled()}, codec="h265")
        yield job("the last segment, after a seek", "h264.mkv", HD, {"height": 720, "seek": 4},
                  {"filters": scaled("w=-2:h=720:"), "seek": 4}, scored=False)
        yield job("three at once", "hevc.mkv", HD, {"height": 720},
                  {"filters": scaled("w=-2:h=720:")}, together=3)
        if card == "nvidia":
            yield job("HDR10 to SDR, 720 lines", "hdr10.mkv", HD,
                      {"height": 720, "extra": ("--tonemap", "sdr", "--depth", "8")},
                      {"filters": ["scale_cuda=w=-2:h=720:format=p010le", CUDA_TONEMAP]},
                      scored=False)
