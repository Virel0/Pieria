"""The jobs `correctness.py` compares, which variants each is for, and those that make video,
seek and read subtitles. A job takes the tools, a file and an empty folder, and gives what
differs (nothing, where the two agree) and a note."""
import difflib
import json
import re

import correctness_media as media
import correctness_probe


def picture_facts(tools, path):
    said = json.loads(tools.theirs(tools.ffprobe, "-select_streams", "v:0", "-show_entries",
                                   "stream=codec_name,width,height,sample_aspect_ratio,pix_fmt,color_range,"
                                   "color_space,color_transfer,color_primaries,field_order", "-of", "json",
                                   path).stdout or b"{}")
    return (said.get("streams") or [{}])[0]


def ssim(tools, one, source, size):
    """Picture by picture, whatever each file's clock; the source turned as its matrix says."""
    graph = (f"[0:v]settb=1/24,setpts=N,format=yuv420p[a];[1:v]settb=1/24,setpts=N,"
             f"scale={size[0]}:{size[1]}:flags=bicubic,format=yuv420p[b];[a][b]ssim")
    done = tools.run([tools.ffmpeg, "-hide_banner", "-nostdin", "-i", one, "-i", source, "-lavfi", graph,
                      "-fps_mode", "passthrough", "-f", "null", "-"])
    found = re.search(r"All:([\d.]+)", tools.said(done, whole=True))
    return float(found.group(1)) if found else 0.0


def begins(tools, file, apart=1.5):
    """Segment starts every `apart` seconds from the first picture, on the file's timeline."""
    first = tools.report(file)["start_ns"] or 0
    # Those flagged D come before an edit list's start: ffmpeg decodes them and shows none.
    times = shown(p for p in media.packets(tools, file, "v:0", hashes=False).get("video 0", [])
                  if "D" not in p.get("flags", ""))
    # A clock that wraps is counted on (docs/decisions/keyframes.md): only the length is ffprobe's.
    apart_ns, begin = round(apart * 1e9), first
    if times and times[0] > first / 1e9:
        begin = round(times[0] * 1e9)
    count = int((times[-1] - times[0]) / apart) if times else 0
    # The first segment starts where the file does, whatever comes before the picture in it.
    return [first, *(begin + n * apart_ns for n in range(1, count))]


def command(tools, file, folder, codec, extra=()):
    video, audio = media.tracks(tools, file)
    return ["transcode", file, folder, "--video", video, "--codec", codec, "--api", "cpu", "--encoder", "cpu",
            *(["--audio", audio, "--audio-codec", "aac", "--channels", 2] if audio is not None else []), *extra]


def shown(listed):
    return sorted(t for p in listed if (t := media.seconds(p, "pts_time")) is not None)


def gap(listed):
    """How long after its picture the sound starts."""
    one, two = shown(listed.get("video 0", [])), shown(listed.get("audio 0", []))
    return two[0] - one[0] if one and two else None


def transcode(codec):
    def job(tools, file, folder):
        if codec == "h264":
            starts = ",".join(map(str, begins(tools, file)))
            done = tools.ours(*command(tools, file, folder / "mine", codec, ["--starts", starts, "--format", "ts"]))
            mine, their = None, folder / "theirs.ts"
            encoder = ["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"]
        else:
            mine, their = folder / "mine.mp4", folder / "theirs.mp4"
            done = tools.ours(*command(tools, file, mine, codec, ["--format", "mp4"]))
            encoder = ["-c:v", "libx265", "-preset", "veryfast", "-x265-params", "log-level=error"]
        # Odd sizes lose their last row and column, as 4:2:0 encoders need.
        # In the encoder's own time base, a frame long, ffmpeg would round the pictures' times.
        encoder += ["-vf", "crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0", "-fps_mode", "passthrough",
                    "-enc_time_base:v", "1:90000"]
        if done.returncode:
            return tools.refused(done), ""
        mine = mine or media.joined(folder / "mine", "seg*.ts")
        tools.theirs(tools.ffmpeg, "-y", "-i", file, "-map", "0:v:0", "-map", "0:a:0?", *encoder, "-crf", "23",
                     "-c:a", "aac", "-ac", "2", their)
        one, two = (media.packets(tools, p, hashes=False) for p in (mine, their))
        times, others = (shown(p.get("video 0", [])) for p in (one, two))
        wrong = []
        if len(times) != len(others):
            wrong.append(f"{len(times)} pictures, ffmpeg {len(others)}")
        elif times:
            off = [n for n, (a, b) in enumerate(zip(times, others))
                   if abs((a - times[0]) - (b - others[0])) > 0.0011]
            if off:
                n = off[0]
                wrong.append(f"{len(off)} picture times differ, first {n}: {times[n] - times[0]:.3f} for "
                             f"{others[n] - others[0]:.3f}")
        mine_gap, their_gap = gap(one), gap(two)
        if (mine_gap is None) != (their_gap is None) or mine_gap is not None and abs(mine_gap - their_gap) > 0.012:
            wrong.append(f"sound starts {mine_gap} s after the picture, ffmpeg {their_gap}")
        ends = [shown(p.get("audio 0", []))[-1:] for p in (one, two)]
        if all(ends) and times and others:
            lengths = [e[0] - t[0] for e, t in zip(ends, (times, others))]
            if abs(lengths[0] - lengths[1]) > 0.05:
                wrong.append(f"sound ends {lengths[0]:.3f} s after the first picture, ffmpeg {lengths[1]:.3f}")
        facts, theirs = picture_facts(tools, mine), picture_facts(tools, their)
        for name in ("width", "height", "sample_aspect_ratio", "color_range", "color_space", "color_transfer",
                     "color_primaries"):
            a, b = (f.get(name) if f.get(name) not in ("unknown", None, "0:1") else None for f in (facts, theirs))
            if name == "sample_aspect_ratio":
                a, b = a or "1:1", b or "1:1"
            if name == "color_range":
                a, b = a or "tv", b or "tv"
            if a != b:
                wrong.append(f"{name} {a}, ffmpeg {b}")
        note = f"{len(times)} pictures"
        if len(times) == len(others) and facts.get("width"):
            size = (theirs["width"], theirs["height"])
            if size == (facts["width"], facts["height"]):
                a, b = ssim(tools, mine, file, size), ssim(tools, their, file, size)
                note += f", SSIM {a:.4f}, ffmpeg {b:.4f}"
                if a < b - 0.02:
                    wrong.append(f"SSIM {a:.4f}, ffmpeg {b:.4f}")
        return wrong, note
    return job


def later(kind):
    """A run that starts at the second segment against the run from the start: a player that seeks
    gets the second run's segments after the first's."""
    def job(tools, file, folder):
        if kind == "copy":
            video, audio = media.tracks(tools, file)
            starts, done = media.starts(tools, file, 1.0)
            if not starts:
                return tools.refused(done), ""
            base = ["remux", file, None, "--video", video, *(["--audio", audio] if audio is not None else []),
                    "--format", "ts"]
        else:
            starts = begins(tools, file)
            base = command(tools, file, None, "h264", ["--format", "ts"])
        if len(starts) < 2:
            return None, "one segment"
        listed = []
        for name, first in (("whole", 0), ("later", 1)):
            words = [folder / name if w is None else w for w in base]
            done = tools.ours(*words, "--starts", ",".join(map(str, starts)), "--from", first)
            if done.returncode:
                return tools.refused(done), ""
            if first == 0:
                (folder / name / "seg0.ts").unlink()
            listed.append(media.packets(tools, media.joined(folder / name, "seg*.ts")))
        whole, late = listed
        wrong = []
        for name in whole:
            one, two = late.get(name, []), whole[name]
            # What was stored after the keyframe but is shown well before it, ahead of a gap, is only
            # in the run from the start.
            if one:
                first = shown(one)[0] - 0.5
                two = [p for p in two if (media.seconds(p, "pts_time") or 0) > first]
            if len(one) != len(two):
                wrong.append(f"{name}: {len(one)} packets, from the start {len(two)}")
            off = [abs(a - b) for a, b in zip(shown(one), shown(two))]
            if off and max(off) > 0.0006:
                wrong.append(f"{name}: times up to {max(off) * 1000:.1f} ms from the run from the start's")
        return wrong, f"{len(starts) - 1} segments"
    return job


def subtitle_streams(tools, file, text):
    return [n for n, s in enumerate(tools.report(file)["streams"])
            if s["details"]["kind"] == "subtitle" and s["details"]["text"] == text]


def cues(form):
    def job(tools, file, folder):
        streams = subtitle_streams(tools, file, True)
        if not streams:
            return None, ""
        wrong = []
        for stream in streams:
            done = tools.ours("subtitles", file, stream, "--to", form)
            if done.returncode:
                wrong += tools.refused(done)
                continue
            codec = ["copy", "ass"] if form == "original" else [form, form]
            other = tools.theirs(tools.ffmpeg, "-i", file, "-map", f"0:{stream}", "-c:s", codec[0], "-f", codec[1], "-")
            one, two = (r.stdout.decode("utf-8", "replace").replace("\r", "").strip().splitlines()
                        for r in (done, other))
            changed = [d for d in difflib.unified_diff(two, one, lineterm="", n=0) if d[:1] in "+-" and d[:3] not in ("+++", "---")]
            if changed:
                wrong.append(f"stream {stream}: {len(changed)} lines differ: " + " / ".join(changed[:4])[:300])
        return wrong, f"{len(streams)} streams"
    return job


def subtitle_pictures(tools, file, folder):
    streams = subtitle_streams(tools, file, False)
    if not streams:
        return None, ""
    folder.joinpath("png").mkdir()
    done = tools.ours("subtitles", file, streams[0], "--pictures", folder / "png")
    if done.returncode:
        return tools.refused(done), ""
    mine = [p for p in json.loads(done.stdout)["pictures"] if p["rects"]]
    said = json.loads(tools.theirs(tools.ffprobe, "-select_streams", streams[0], "-show_frames", "-of", "json",
                                   file).stdout or b"{}")
    start = (tools.report(file)["start_ns"] or 0) / 1e9
    other = [f for f in said.get("frames", []) if f.get("num_rects")]
    wrong = []
    if len(mine) != len(other):
        wrong.append(f"{len(mine)} pictures, ffmpeg {len(other)}")
    off = [(a["start_ns"] / 1e9, float(b["pts_time"]) - start) for a, b in zip(mine, other)
           if "pts_time" in b and abs(a["start_ns"] / 1e9 - (float(b["pts_time"]) - start)) > 0.0015]
    if off:
        wrong.append(f"{len(off)} start elsewhere, first {off[0][0]} for {off[0][1]:.3f}")
    rects = [(len(a["rects"]), b["num_rects"]) for a, b in zip(mine, other)]
    if any(a != b for a, b in rects):
        wrong.append(f"rectangles {rects}")
    drawn = [n for n, p in enumerate(mine[:4]) if not same_drawing(tools, file, folder, streams[0], p, start)]
    if drawn:
        wrong.append(f"pictures {drawn} drawn otherwise")
    return wrong, f"{len(mine)} pictures"


def same_drawing(tools, file, folder, stream, picture, start):
    """A picture laid on grey by ffmpeg from the file, and from Pieria's PNG files."""
    size = f"{picture['width']}x{picture['height']}"
    at = picture["start_ns"] / 1e9 + start + 0.06
    form = ["-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"]
    one = tools.theirs(tools.ffmpeg, "-copyts", "-canvas_size", size, "-i", file, "-filter_complex",
                       f"color=gray:s={size}:r=25:d={at + 1},format=gbrp[c];[c][0:{stream}]overlay=format=gbrp,"
                       f"select=gte(t\\,{at})", *form).stdout
    inputs, graph, last = [], f"color=gray:s={size}:d=1,format=gbrp[p0]", "p0"
    for n, rect in enumerate(picture["rects"]):
        inputs += ["-i", folder / "png" / rect["file"]]
        graph += f";[{last}][{n}:v]overlay={rect['x']}:{rect['y']}:format=gbrp[p{n + 1}]"
        last = f"p{n + 1}"
    two = tools.theirs(tools.ffmpeg, *inputs, "-filter_complex", graph, "-map", f"[{last}]", *form).stdout
    return len(one) == len(two) > 0 and max(abs(a - b) for a, b in zip(one, two)) <= 2


def fonts(tools, file, folder):
    found = [a for a in tools.report(file)["attachments"] if "font" in (a["media_type"] or "")]
    if not found:
        return None, ""
    folder.joinpath("mine").mkdir()
    done = tools.ours("fonts", file, folder / "mine")
    place = found[0]["index"]
    tools.theirs(tools.ffmpeg, "-y", f"-dump_attachment:{place}", folder / "theirs", "-i", file, "-t", "0", "-f",
                 "null", "-")
    same = (folder / "mine" / f"font{place}").read_bytes() == (folder / "theirs").read_bytes()
    return tools.refused(done) if done.returncode else [] if same else ["the font's bytes differ"], ""


COPIED = ("h264", "hevc")

# Each job's name, what does it, and whether a variant with this video and audio codec has it.
JOBS = {
    "probe": (correctness_probe.run, lambda v, a: True),
    "keyframes": (media.keyframes, lambda v, a: v),
    "copy to TS": (media.copy_segments("ts"), lambda v, a: v in COPIED),
    "copy to fMP4": (media.copy_segments("fmp4"), lambda v, a: v in COPIED),
    "copy to Matroska": (media.copy_matroska, lambda v, a: True),
    "decode": (media.pictures, lambda v, a: v),
    "decode sound": (media.sound, lambda v, a: a),
    "sound from 1.7 s": (media.window, lambda v, a: a),
    **{f"convert to {to}": (media.convert(to), lambda v, a: a and not v) for to in media.ENCODERS},
    "transcode to H.264": (transcode("h264"), lambda v, a: v),
    "transcode to H.265": (transcode("h265"), lambda v, a: v),
    "copy after a seek": (later("copy"), lambda v, a: v in COPIED),
    "transcode after a seek": (later("transcode"), lambda v, a: v),
    "to WebVTT": (cues("webvtt"), lambda v, a: True),
    "to ASS": (cues("ass"), lambda v, a: True),
    "own ASS script": (cues("original"), lambda v, a: v == "ass"),
    "subtitle pictures": (subtitle_pictures, lambda v, a: True),
    "fonts": (fonts, lambda v, a: True),
}
