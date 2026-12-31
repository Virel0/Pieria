"""How `compare.py` tells that Pieria's answer is right: against ffmpeg's own answer, or by
decoding what both wrote with ffmpeg. Each check takes the tools, the file and both sides' runs
(a folder `out`, standard output in the file `stdout`, standard error as `said`), and gives
whether it holds and what was seen."""
import array
import hashlib
import json
import math
import os
import re
import subprocess

NAMES = {"mpeg4part2": "mpeg4", "pcm": "pcm_s16le"}
# Codecs Pieria has no decoder for are named by the tag in the file.
TAGS = {"WMV2": "wmv2", "0x0161": "wmav2"}


def probe(tools, file, ours, theirs):
    mine, other = json.loads(ours.stdout.read_text()), json.loads(theirs.stdout.read_text())
    wrong = []
    streams = [s for s in other["streams"] if s["codec_type"] in ("video", "audio", "subtitle")]
    if len(streams) != len(mine["streams"]):
        return False, f"{len(mine['streams'])} streams, ffprobe {len(streams)}"
    # A transport or program stream's order differs between readers; each kind keeps its own.
    for one, two in zip(sorted(mine["streams"], key=lambda s: s["details"]["kind"]),
                        sorted(streams, key=lambda s: s["codec_type"])):
        facts, codec = one["details"], one["codec"]
        codec = TAGS.get(codec["other"], codec) if isinstance(codec, dict) else (
            NAMES.get(codec, codec))
        if codec != two["codec_name"]:
            wrong.append(f"codec {codec}, ffprobe {two['codec_name']}")
        for name, their in (("width", "width"), ("height", "height"), ("channels", "channels"),
                            ("sample_rate", "sample_rate")):
            if name in facts and str(facts[name]) != str(two.get(their)):
                wrong.append(f"{name} {facts[name]}, ffprobe {two.get(their)}")
    length, reference = mine["duration_ns"], other["format"].get("duration")
    if length and reference and abs(length / 1e9 - float(reference)) > 0.1:
        wrong.append(f"{length / 1e9:.2f} s, ffprobe {float(reference):.2f}")
    return not wrong, "; ".join(wrong)


def keyframes(tools, file, ours, theirs):
    mine = [k["pts_ns"] / 1e9 for k in json.loads(ours.stdout.read_text())["keyframes"]]
    found = [float(line.split(",")[0]) for line in theirs.stdout.read_text().splitlines()
             if re.match(r"[\d.]+,.*K", line)]
    lost = [t for t in found if not any(abs(t - m) < 0.0015 for m in mine)]
    return bool(found) and not lost, f"{len(mine)} keyframes, {len(lost)} of ffprobe's missing"


def cues(tools, file, ours, theirs):
    def lines(run):
        rows = run.stdout.read_text().replace("\r", "").splitlines()
        return [r for r in rows if "-->" in r or r.startswith("Dialogue:")]
    mine, other = lines(ours), lines(theirs)
    return bool(other) and mine == other, f"{len(mine)} cues, ffmpeg {len(other)}"


def same_file(name):
    def check(tools, file, ours, theirs):
        return (ours.out / name).read_bytes() == (theirs.out / name).read_bytes(), ""
    return check


def loudness(tools, file, ours, theirs):
    mine = json.loads(ours.stdout.read_text())["integrated_lufs"]
    shown = re.search(r'"input_i"\s*:\s*"([-\d.]+)"', theirs.said)
    # `loudnorm` strays from BS.1770, so the meter itself decides (docs/decisions/loudness.md).
    meter = subprocess.run([tools.ffmpeg, "-hide_banner", "-nostats", "-nostdin", "-i", str(file),
                            "-map", "0:a:0", "-vn", "-af", "ebur128", "-f", "null", "-"],
                           capture_output=True, text=True).stderr
    other = float(re.findall(r"I:\s*([-\d.]+) LUFS", meter)[-1])
    return abs(mine - other) <= 0.1, f"{mine:.2f} LUFS, ebur128 {other:.1f}" + (
        f", loudnorm {float(shown.group(1)):.2f}" if shown else "")


def ratio(one, two):
    """How far `two` stands above its difference from `one`, in dB, over the first ten seconds."""
    signal = sum(b * b for b in two)
    noise = sum((a - b) ** 2 for a, b in zip(one, two))
    return math.inf if noise == 0 else 10 * math.log10(max(signal, 1e-20) / noise)


def samples(exact, apart=60):
    """Bit for bit, or the difference `apart` dB below the sound."""
    def check(tools, file, ours, theirs):
        mine, other = ours.stdout.stat().st_size, theirs.stdout.stat().st_size
        note = f"{mine} bytes, ffmpeg {other}"
        if exact:
            same = digest(ours.stdout) == digest(theirs.stdout)
            return same, note if mine != other else "bit for bit" if same else "samples differ"
        kind, wide = ("f", 4) if "f32le" in ours.asked else ("h", 2)
        length = 10 * 48000 * 2 * wide
        with ours.stdout.open("rb") as one, theirs.stdout.open("rb") as two:
            db = ratio(array.array(kind, one.read(length)), array.array(kind, two.read(length)))
        return db > apart and abs(mine - other) <= other * 0.001, f"{note}, {db:.0f} dB apart"
    return check


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def converted(name, lossless):
    def check(tools, file, ours, theirs):
        def decoded(path):
            raw = tools.read(tools.ffmpeg, "-v", "error", "-xerror", "-i", path, "-map", "0:a:0",
                             "-ar", "44100", "-f", "s16le", "pipe:1")
            return len(raw) / 4 / 44100, hashlib.sha256(raw).hexdigest()
        (mine, sum_), (source, wanted) = decoded(ours.out / name), decoded(file)
        size, other = (r.out.joinpath(name).stat().st_size for r in (ours, theirs))
        note = f"{size / 1e6:.2f} MB, ffmpeg {other / 1e6:.2f}"
        if lossless:
            return sum_ == wanted, note
        return abs(mine - source) < 0.06, f"{note}, {mine:.2f} s of {source:.2f}"
    return check


def shown_keys(tools, file, apart):
    """When key pictures `apart` seconds or more from the last one taken are shown, with everything
    decoded, from the first picture on. ffmpeg skipping to key pictures takes others of VP9 too, and
    gives AVI's the times they are decoded at."""
    said = tools.read(tools.ffprobe, "-v", "error", "-select_streams", "v:0", "-show_entries",
                      "frame=key_frame,best_effort_timestamp_time", "-of", "csv=p=0", file)
    shown = re.findall(r"^([01]),([\d.]+)", said.decode(), re.M)
    first, taken = float(shown[0][1]), []
    for key, time in ((k, float(t) - first) for k, t in shown):
        if key == "1" and (not taken or time - taken[-1] >= apart):
            taken.append(time)
    return taken


def previews(tools, file, ours, theirs):
    index = json.loads(ours.stdout.read_text())
    times = [float(t) for t in re.findall(r"showinfo.*?pts_time:\s*([\d.]+)", theirs.said)]
    sheets = len(list(theirs.out.glob("*.jpg")))

    def same_as(wanted):
        return len(wanted) == len(index["times"]) and all(
            abs(a - b) < 0.0015 for a, b in zip(wanted, index["times"]))
    same, added = same_as(times), ""
    if not same:
        same = same_as(shown_keys(tools, file, 10))
        added = "; ffmpeg's times aren't its key pictures'"
    alike = ssim(tools, [ours.out / "0.jpg"], [theirs.out / "0.jpg"], "")
    return same and sheets == index["sheets"] and alike > 0.95, (
        f"{len(index['times'])} pictures, ffmpeg {len(times)}; sheets alike to SSIM {alike:.3f}"
        + (added if same else ""))


def black(tools, file, ours, theirs):
    mine = {f["t"] for f in json.loads(ours.stdout.read_text())["frames"] if f["pblack"] >= 80}
    rows = re.findall(r"pblack:(\d+).*?\bt:([\d.]+)", theirs.said)
    other = {int(float(t)) for share, t in rows if int(share) >= 80}
    return bool(rows) and mine == other, f"{len(mine)} black seconds, ffmpeg {len(other)}"


def frames(tools, file, ours, theirs):
    """Decoded again on both sides, every sample compared through a hash."""
    depth = tools.report(file)["streams"][0]["details"].get("bit_depth") or 8
    form = ["-pix_fmt", "p010le" if depth > 8 else "nv12"]
    sums = []
    for run, added in ((ours, []), (theirs, form)):
        pipe = run.out / "pictures"
        os.mkfifo(pipe)
        args = [str(a) for a in run.commands[0]]
        at = args.index("/dev/null")
        args[at:at + 1] = [*added, str(pipe)]
        with subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL):
            total, size = hashlib.sha256(), 0
            with pipe.open("rb") as stream:
                while block := stream.read(1 << 20):
                    total.update(block)
                    size += len(block)
        sums.append((size, total.hexdigest()))
    same = sums[0] == sums[1]
    return same, "every sample ffmpeg's" if same else f"{sums[0][0]} bytes, ffmpeg {sums[1][0]}"


def joined(run):
    """A run's segments as one file, in order, or the whole file it wrote."""
    whole = list(run.out.glob("whole.*"))
    if whole:
        return whole[0], 1
    parts = [p for p in run.out.glob("seg*") if p.suffix in (".ts", ".m4s", ".mp4")]
    parts.sort(key=lambda p: int(re.sub(r"\D", "", p.stem)))
    target = run.out / "joined"
    with target.open("wb") as one:
        for part in [*run.out.glob("init*.mp4"), *parts]:
            one.write(part.read_bytes())
    return target, len(parts)


def ssim(tools, one, two, scale):
    # Picture by picture, whatever each file's clock.
    graph = (f"[0:v]settb=1/24,setpts=N,format=yuv420p[a];"
             f"[1:v]settb=1/24,setpts=N,{scale}format=yuv420p[b];[a][b]ssim")
    said = subprocess.run([tools.ffmpeg, "-hide_banner", "-nostdin", "-i", str(one[0]), "-i",
                           str(two[0]), "-lavfi", graph, "-fps_mode", "passthrough", "-f", "null",
                           "-"], capture_output=True, text=True).stderr
    found = re.search(r"All:([\d.]+)", said)
    return float(found.group(1)) if found else 0.0


def vmaf(tools, one, two, scale):
    """VMAF's default model, the mean of all pictures; None where ffmpeg hasn't got it."""
    graph = (f"[0:v]settb=1/24,setpts=N,format=yuv420p[a];[1:v]settb=1/24,setpts=N,{scale}"
             f"format=yuv420p[b];[a][b]libvmaf=n_threads={os.cpu_count()}")
    said = subprocess.run([tools.ffmpeg, "-hide_banner", "-nostdin", "-i", str(one), "-i",
                           str(two), "-lavfi", graph, "-fps_mode", "passthrough", "-f", "null",
                           "-"], capture_output=True, text=True).stderr
    found = re.search(r"VMAF score: ([\d.]+)", said)
    return float(found.group(1)) if found else None


def scores(tools, file, path, size):
    """How near the pictures of `path` are to `file`'s, by SSIM and, if asked for, VMAF."""
    scale = f"scale={size['width']}:{size['height']}:flags=bicubic,"
    found = {"ssim": ssim(tools, [path], [file], scale)}
    seen = vmaf(tools, path, file, scale) if tools.vmaf else None
    return found if seen is None else {**found, "vmaf": seen}


def video_of(tools, path):
    said = json.loads(tools.read(tools.ffprobe, "-v", "error", "-select_streams", "v:0",
                                 "-count_packets", "-show_entries",
                                 "stream=codec_name,width,height,nb_read_packets", "-of", "json",
                                 path))
    return said["streams"][0]


def decoded_sum(tools, path):
    done = subprocess.run([tools.ffmpeg, "-v", "error", "-i", str(path), "-map", "0:v:0",
                           "-fps_mode", "passthrough", "-f", "framemd5", "-"],
                          capture_output=True, text=True)
    return [row.split(",")[-1].strip() for row in done.stdout.splitlines() if row[:1] != "#"]


def copied(tools, file, ours, theirs):
    (mine, parts), (other, _) = joined(ours), joined(theirs)
    counts = [int(video_of(tools, p)["nb_read_packets"]) for p in (mine, other)]
    note = f"{parts} segments, {counts[0]} pictures, ffmpeg {counts[1]}"
    if counts[0] != counts[1]:
        return False, note
    if counts[0] < 2000 and decoded_sum(tools, mine) != decoded_sum(tools, file):
        return False, note + "; decoded pictures differ from the source's"
    return True, note


def bits(run):
    parts = [p for p in run.out.iterdir() if p.suffix in (".ts", ".m4s", ".mp4", ".mkv")]
    return sum(p.stat().st_size for p in parts)


def encoded(scored):
    def check(tools, file, ours, theirs):
        (mine, parts), (other, wanted) = joined(ours), joined(theirs)
        one, two = video_of(tools, mine), video_of(tools, other)
        note = (f"{one['width']}x{one['height']}, {one['nb_read_packets']} pictures in {parts}, "
                f"ffmpeg {two['nb_read_packets']} in {wanted}; bytes {bits(ours) / max(bits(theirs), 1):.3f} of ffmpeg's")
        same = all(one[k] == two[k] for k in ("codec_name", "width", "height"))
        if (one["nb_read_packets"], parts) != (two["nb_read_packets"], wanted):
            # ffmpeg repeats pictures to fill a gap, so the file's own count is right too.
            held = video_of(tools, file)["nb_read_packets"]
            note += f"; the file holds {held}"
            same = same and one["nb_read_packets"] == held
        if scored:
            # Once for a run of ours, however many of ffmpeg's variants it's checked against.
            ours.scores = ours.scores or scores(tools, file, mine, one)
            theirs.scores = scores(tools, file, other, one)
            for key, form in (("ssim", ".4f"), ("vmaf", ".2f")):
                if key in ours.scores and key in theirs.scores:
                    note += (f"; {key.upper()} {ours.scores[key]:{form}}, "
                             f"ffmpeg {theirs.scores[key]:{form}}")
            same = same and ours.scores["ssim"] > theirs.scores["ssim"] - 0.02
        return same, note
    return check
