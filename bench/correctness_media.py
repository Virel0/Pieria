"""Compares what Pieria and ffmpeg make of a file's packets, pictures and sound."""
import array
import hashlib
import json
import math
import re


def packets(tools, path, stream=None, hashes=True):
    """Each stream's packets as ffprobe lists them, by kind and place."""
    done = tools.theirs(tools.ffprobe, *(["-select_streams", stream] if stream else []),
                        "-show_entries", "stream=index,codec_type:packet=stream_index,pts_time,"
                        "dts_time,duration_time,size,flags,data_hash",
                        *(["-show_data_hash", "md5"] if hashes else []), "-of", "json", path)
    said = json.loads(done.stdout or b"{}")
    kinds, count = {}, {}
    for s in said.get("streams", []):
        kind = s.get("codec_type", "none")
        kinds[s["index"]] = f"{kind} {count.setdefault(kind, 0)}"
        count[kind] += 1
    found = {name: [] for name in kinds.values()}
    for p in said.get("packets", []):
        if p["stream_index"] in kinds:
            found[kinds[p["stream_index"]]].append(p)
    return found


def seconds(packet, name):
    value = packet.get(name)
    return None if value in (None, "N/A") else float(value)


def compare_packets(mine, other, apart=0.0000151):
    """What differs between two listings of the same streams. Times may be a tick of 90 kHz apart."""
    wrong = []
    for name in sorted(set(mine) | set(other)):
        one, two = mine.get(name), other.get(name)
        if one is None or two is None:
            wrong.append(f"{name} only in {'ffmpeg' if one is None else 'Pieria'}'s")
            continue
        if len(one) != len(two):
            wrong.append(f"{name}: {len(one)} packets, ffmpeg {len(two)}")
        pairs = align(one, two)
        for field in ("pts_time", "dts_time", "duration_time"):
            gaps = [(seconds(a, field), seconds(b, field)) for a, b in pairs]
            # What ffmpeg leaves out can't be compared.
            gaps = [(a, b) for a, b in gaps if b is not None and (a is None or abs(a - b) > apart)]
            if gaps:
                a, b = gaps[0]
                wrong.append(f"{name}: {field[:-5]} differs in {len(gaps)} of {len(pairs)}, "
                             f"first {a} for {b}")
        changed = [n for n, (a, b) in enumerate(pairs) if a["data_hash"] != b["data_hash"]]
        if changed:
            a, b = pairs[changed[0]]
            wrong.append(f"{name}: bytes differ in {len(changed)} of {len(pairs)}, first {changed[0]} "
                         f"({a['size']} bytes for {b['size']})")
        keys = sum(a["flags"][:1] != b["flags"][:1] for a, b in pairs)
        if keys:
            wrong.append(f"{name}: keyframe flag differs in {keys}")
    return wrong


def align(one, two):
    """Pairs of packets, the shorter list started where its first packet's bytes are in the longer."""
    if len(one) != len(two) and one and two:
        for a, b, turn in ((one, two, False), (two, one, True)):
            at = next((n for n, p in enumerate(b) if p["data_hash"] == a[0]["data_hash"]), None)
            if at:
                b = b[at:]
                return list(zip(b, a)) if turn else list(zip(a, b))
    return list(zip(one, two))


def joined(folder, pattern):
    """The segments of a folder as one file."""
    parts = sorted(folder.glob(pattern), key=lambda p: int(re.sub(r"\D", "", p.stem)))
    target = folder / f"joined{parts[0].suffix if parts else ''}"
    with target.open("wb") as one:
        for part in [*folder.glob("init*.mp4"), *parts]:
            one.write(part.read_bytes())
    return target


def starts(tools, file, apart=0.0):
    """Keyframes at least `apart` seconds after one another, and the first."""
    done = tools.ours("keyframes", file)
    if done.returncode:
        return None, done
    found = []
    for key in json.loads(done.stdout)["keyframes"]:
        if key["pts_ns"] is not None and (not found or key["pts_ns"] >= found[-1] + apart * 1e9):
            found.append(key["pts_ns"])
    return found, done


def keyframes(tools, file, folder):
    found, done = starts(tools, file)
    if found is None:
        return tools.refused(done), ""
    key = tools.video(file)
    their = packets(tools, file, "v:0", hashes=False).get("video 0", [])
    other = [seconds(p, "pts_time") for p in their if p["flags"].startswith("K") and "D" not in p["flags"]]
    if None in other:
        # AVI gives no presentation times, and ffprobe none either.
        return ([] if len(found) == len(other) else [f"{len(found)} keyframes, ffprobe {len(other)}"]), "counted"
    mine = [t / 1e9 for t in found]
    # Both on the file's own timeline, to a millisecond as Matroska keeps them.
    lost = [t for t in other if t is not None and not any(abs(t - m) < 0.0011 for m in mine)]
    more = [t for t in mine if not any(o is not None and abs(t - o) < 0.0011 for o in other)]
    wrong = []
    if lost:
        wrong.append(f"{len(lost)} of ffprobe's {len(other)} keyframes missing, first {lost[0]}")
    if more:
        wrong.append(f"{len(more)} keyframes ffprobe hasn't, first {more[0]}")
    return wrong, f"{len(mine)} keyframes of {key['codec']}"


def tracks(tools, file):
    """The places of the first video and first audio stream."""
    listed = tools.report(file)["streams"]
    place = {}
    for n, stream in enumerate(listed):
        place.setdefault(stream["details"]["kind"], n)
    return place.get("video"), place.get("audio")


def copy_segments(form):
    """`pieria remux` into segments against ffmpeg's copy as an HLS muxer writes it."""
    def job(tools, file, folder):
        video, audio = tracks(tools, file)
        begin, done = starts(tools, file, 1.0)
        if not begin:
            return tools.refused(done), ""
        offset = ["--offset-ms", 10000] if form == "fmp4" else []
        done = tools.ours("remux", file, folder / "mine", "--video", video,
                          *(["--audio", audio] if audio is not None else []), "--starts",
                          ",".join(map(str, begin)), "--format", form, *offset)
        if done.returncode:
            return tools.refused(done), ""
        other = tools.copy(file, folder / "theirs", form, video, audio)
        if other.returncode:
            return [f"ffmpeg failed: {tools.said(other)}"], ""
        ending = "ts" if form == "ts" else "m4s"
        one, two = (packets(tools, joined(folder / side, f"seg*.{ending}")) for side in ("mine", "theirs"))
        one, two = ({k: v for k, v in s.items() if k.startswith(("video", "audio"))} for s in (one, two))
        held = " ".join(f"{len(v)} {k.split()[0]}" for k, v in one.items())
        return compare_packets(one, two), f"{len(begin)} segments, {held}"
    return job


def copy_matroska(tools, file, folder):
    """`pieria remux --format mkv` of the streams it can take, against ffmpeg's copy of the same."""
    mine, their = folder / "mine.mkv", folder / "theirs.mkv"
    done = tools.ours("remux", file, mine, "--format", "mkv")
    if done.returncode:
        return tools.refused(done), ""
    tools.theirs(tools.ffmpeg, "-y", "-i", file, "-map", "0", "-c", "copy", their)
    return compare_packets(packets(tools, mine), packets(tools, their), 0.0011), ""


def frame_sums(raw, size):
    return [hashlib.md5(raw[n:n + size]).digest() for n in range(0, len(raw), size)]


# How ffmpeg writes each codec's elementary stream, from files the decode commands don't open.
STREAMS = {"h264": ("h264", ["-bsf:v", "h264_mp4toannexb"]), "hevc": ("hevc", ["-bsf:v", "hevc_mp4toannexb"]),
           "mpeg2video": ("mpeg2video", []), "mpeg1video": ("mpeg1video", [])}


def pictures(tools, file, folder):
    """Every decoded sample against ffmpeg's own decoder's."""
    facts = tools.video(file)
    mine, codec = folder / "mine.yuv", facts["codec"]
    if codec == "mpeg4part2":  # Only its transcodes decode it: neither command writes its samples.
        return None, ""
    mpeg = codec in ("mpeg2video", "mpeg1video")
    if mpeg or codec in STREAMS and tools.report(file)["container"] in ("mpegts", "mpegps", "avi"):
        stream, form = folder / "stream", STREAMS[codec]
        tools.theirs(tools.ffmpeg, "-y", "-i", file, "-map", "0:v:0", "-c", "copy", *form[1], "-f", form[0], stream)
        file = stream
    if mpeg:
        done, form = tools.ours("decode", file, "-o", mine), None
    else:
        done = tools.ours("gpu-decode", file, "-o", mine, "--api", "cpu")
        form = "p010le" if (facts["bit_depth"] or 8) > 8 else "nv12"
    if done.returncode:
        return tools.refused(done), ""
    said = json.loads(done.stdout)
    their = folder / "theirs.yuv"
    # ffmpeg's transform for MPEG-1 and 2 is an approximation unless told (docs/decisions/mpeg2-idct.md),
    # and film grain is a player's to add where a decoder says it left it out.
    how = ["-idct", "faani"] if mpeg else ["-export_side_data", "film_grain"] if said.get("grain_left_out") else []
    tools.theirs(tools.ffmpeg, "-noautorotate", *how, "-i", file, "-map", "0:v:0", "-noautoscale",
                 "-fps_mode", "passthrough", *(["-pix_fmt", form] if form else []), "-f", "rawvideo", their)
    wide, high = facts["width"], facts["height"]
    size = (wide * high + 2 * ((wide + 1) // 2) * ((high + 1) // 2)) * (2 if form == "p010le" else 1)
    if facts["chroma"] == "yuv422":
        size = wide * high * 2
    one, two = (frame_sums(p.read_bytes(), size) for p in (mine, their))
    note = f"{len(one)} pictures"
    wrong = []
    if len(one) != len(two):
        wrong.append(f"{len(one)} pictures, ffmpeg {len(two)}")
    shift = 0
    if one and two and one[0] != two[0]:
        shift = next((n for n in range(1, 40) if two[n:n + 1] == one[:1]), 0) or -next(
            (n for n in range(1, 40) if one[n:n + 1] == two[:1]), 0)
    pairs = list(zip(one[max(0, -shift):], two[max(0, shift):]))
    changed = [n for n, (a, b) in enumerate(pairs) if a != b]
    if changed:
        wrong.append(f"{len(changed)} of {len(pairs)} pictures differ, first {changed[0]}, "
                     f"PSNR {psnr(tools, mine, their, facts, form):.0f} dB")
    if shift:
        wrong.append(f"starts {shift} pictures off")
    lost = {k: said[k] for k in ("skipped_slices", "dropped_pictures", "missing_references",
                                 "damaged_slices") if said.get(k)}
    return wrong, note + (f", {lost}" if lost else "")


def psnr(tools, one, two, facts, form):
    form = form or ("yuv422p" if facts["chroma"] == "yuv422" else "yuv420p")
    raw = ["-f", "rawvideo", "-pix_fmt", form, "-s", f"{facts['width']}x{facts['height']}"]
    done = tools.run([tools.ffmpeg, "-hide_banner", "-nostdin", *raw, "-i", one, *raw, "-i", two, "-lavfi", "psnr",
                      "-f", "null", "-"])
    found = re.search(r"average:([\d.]+|inf)", tools.said(done, whole=True))
    return float(found.group(1)) if found else 0.0


def error_db(one, two):
    """How far the difference lies below the sound of `two`, in dB, and both levels."""
    count = min(len(one), len(two))
    signal = sum(b * b for b in two[:count])
    noise = sum((a - b) ** 2 for a, b in zip(one, two))
    own = sum(a * a for a in one[:count])
    level = 10 * math.log10(max(own, 1e-20) / max(signal, 1e-20))
    return (math.inf if noise == 0 else 10 * math.log10(max(signal, 1e-20) / noise)), level


def compare_sound(one, two, channels, apart, shifts=()):
    """`one` against `two`, interleaved floats: their lengths, error and level."""
    one, two = array.array("f", one[:len(one) // 4 * 4]), array.array("f", two[:len(two) // 4 * 4])
    wrong = []
    if len(one) != len(two):
        wrong.append(f"{len(one) // channels} samples, ffmpeg {len(two) // channels}")
    if not one or not two:
        return wrong or [], "no sound"
    db, level = error_db(one, two)
    if db < apart:
        # Shifted by a delay one side keeps and the other drops?
        window = 12000 * channels
        for shift in shifts:
            step = shift * channels
            a, b = (one[step:], two) if shift > 0 else (one, two[-step:])
            near, _ = error_db(a[window:2 * window], b[window:2 * window])
            if near > max(apart, db):
                wrong.append(f"starts {shift} samples later than ffmpeg's")
                db, level = error_db(a, b)
                break
    if db < apart:
        wrong.append(f"{db:.0f} dB apart from ffmpeg's, level {level:+.2f} dB")
    return wrong, f"{len(one) // channels} samples, {db:.0f} dB"


LOSSLESS = ("flac", "alac", "pcm", "truehd", "wavpack", "ape", "mlp")


def apart_for(codec):
    # AC-3 fills empty bands with noise of the decoder's choice (docs/observations/ac3-decoding.md).
    return math.inf if codec in LOSSLESS else 30 if codec in ("ac3", "eac3") else 70


def reader(codec):
    """What ffmpeg decodes with: for Opus libopus, whose samples RFC 6716's own decoder gives
    (docs/observations/opus-decoding.md); ffmpeg's own decoder differs from it in SILK frames."""
    return ["-c:a", "libopus"] if codec == "opus" else []


def sound(tools, file, folder):
    facts = tools.audio(file)
    done = tools.ours("pcm", file, "--format", "f32le")
    if done.returncode:
        return tools.refused(done), ""
    other = tools.theirs(tools.ffmpeg, *reader(facts["codec"]), "-i", file, "-map", "0:a:0", "-f", "f32le", "-")
    channels = facts["channels"] or 2
    difference = (len(done.stdout) - len(other.stdout)) // 4 // channels
    shifts = [s for n in (difference, 256, 312, 576, 1024, 1105, 1152, 2048, 2112, 5186) for s in (n, -n) if s]
    return compare_sound(done.stdout, other.stdout, channels, apart_for(facts["codec"]), shifts)


def window(tools, file, folder):
    """A second of sound from 1.7 s into the file against that stretch of ffmpeg's whole decode:
    ffmpeg's own windows start on a decoder that hasn't settled (docs/observations/pcm-windows.md)."""
    facts, container = tools.audio(file), tools.report(file)["container"]
    done = tools.ours("pcm", file, "--format", "f32le", "--from", 1.7, "--duration", 1)
    if done.returncode:
        return tools.refused(done), ""
    # Without -copyts the filter's times count from the file's start, or in a transport stream
    # from the start of the streams mapped.
    said = tools.audio_facts(file)
    rate, channels, begin = int(said["sample_rate"]), said["channels"], 1.6
    if container == "mpegts":
        begin -= float(said["start_time"]) - tools.start(file)
    other = tools.theirs(tools.ffmpeg, *reader(facts["codec"]), "-i", file, "-map", "0:a:0", "-af",
                         f"atrim=start={begin}:duration=1.2,asetpts=PTS", "-f", "f32le", "-")
    one, two = (array.array("f", r[:len(r) // 4 * 4]) for r in (done.stdout, other.stdout))
    wanted, lead = max(0, min(rate, len(two) // channels - rate // 10)), rate // 10
    wrong = []
    if abs(len(one) // channels - wanted) > rate // 1000 and len(one) // channels != rate:
        wrong.append(f"{len(one) // channels} samples, ffmpeg {wanted}")
    if not one and not wanted:
        return wrong, "no sound"
    apart, best = min(60, apart_for(facts["codec"])), (-99.0, 0)
    piece = one[rate // 10 * channels:rate // 5 * channels]
    # Times rounded to a millisecond, and a frame's start, move it by a few samples.
    for shift in sorted(range(-rate // 200, rate // 200 + 1), key=abs):
        at = (lead + rate // 10 + shift) * channels
        db, _ = error_db(piece, two[at:at + len(piece)])
        best = max(best, (db, shift))
        if db >= apart:
            break
    if best[0] < apart:
        wrong.append(f"isn't ffmpeg's sound of that time: {best[0]:.0f} dB at best")
    elif abs(best[1]) > rate / 1000 + 1:
        wrong.append(f"starts {best[1]} samples from ffmpeg's place")
    return wrong, f"{len(one) // channels} samples, {best[0]:.0f} dB, {best[1]} off"


# Each encoder's file ending, ffmpeg's name for it, and the error in dB that is enough whatever
# ffmpeg's: how two lossy encoders place their noise is for a listening model, not for this.
ENCODERS = {"aac": ("m4a", "aac", 25), "alac": ("m4a", "alac", math.inf), "flac": ("flac", "flac", math.inf),
            "opus": ("opus", "libopus", 12), "mp3": ("mp3", "libmp3lame", 12), "eac3": ("eac3", "eac3", 20)}


def aligned(one, source, channels):
    """[`error_db`] at the delay that fits best: raw MP3 and E-AC-3 keep their encoder's, which a
    header may or may not tell the decoder to drop."""
    found = (0, *error_db(one, source))
    for delay in (256, 1056, 1105, 1152, 1681):
        if found[1] >= 12:
            break
        found = max(found, (delay, *error_db(one[delay * channels:], source)), key=lambda f: f[1])
    return found


def convert(to):
    """`pieria convert` against ffmpeg's encoder: both outputs decoded by ffmpeg."""
    def job(tools, file, folder):
        ending, encoder, enough = ENCODERS[to]
        mine, their = folder / f"mine.{ending}", folder / f"theirs.{ending}"
        done = tools.ours("convert", file, mine, "--to", to)
        if done.returncode:
            return tools.refused(done), ""
        other = tools.theirs(tools.ffmpeg, "-y", "-i", file, "-map", "0:a:0", "-c:a", encoder, their)
        if other.returncode:
            return [f"ffmpeg failed: {tools.said(other)}"], ""
        one, two = (tools.audio_facts(p) for p in (mine, their))
        wrong = [f"{name} {one[name]}, ffmpeg {two[name]}" for name in ("sample_rate", "channels", "channel_layout")
                 if one.get(name) != two.get(name)]
        if abs(float(one.get("start_time") or 0) - float(two.get("start_time") or 0)) > 0.0015:
            wrong.append(f"starts at {one['start_time']}, ffmpeg {two['start_time']}")
        rate, channels = int(two["sample_rate"]), two["channels"]
        raw = [tools.theirs(tools.ffmpeg, "-i", p, "-map", "0:a:0", "-ac", channels, "-ar", rate, "-f", "f32le",
                            "-").stdout for p in (mine, their)]
        source = tools.theirs(tools.ffmpeg, *reader(tools.audio(file)["codec"]), "-i", file, "-map", "0:a:0", "-ac", channels, "-ar",
                              rate, "-f", "f32le", "-").stdout
        counts = [len(r) // 4 // channels for r in (*raw, source)]
        if abs(counts[0] - counts[1]) > (0 if to in ("alac", "flac") else 1):
            wrong.append(f"{counts[0]} samples, ffmpeg {counts[1]}, source {counts[2]}")
        floats = [array.array("f", r[:len(r) // 4 * 4]) for r in (*raw, source)]
        if not floats[2]:
            return wrong, "no sound"
        (_, ours, level), (_, theirs, usual) = (aligned(f, floats[2], channels) for f in floats[:2])
        # What the decoders alone differ by counts as the same.
        floor = apart_for(tools.audio(file)["codec"]) - 6
        if ours < min(theirs - 10, floor, enough):
            wrong.append(f"{ours:.0f} dB from the source, ffmpeg {theirs:.0f}")
        if to == "mp3":  # LAME turns everything down to 0.95.
            usual -= 20 * math.log10(0.95)
        if abs(level - usual) > 0.3:
            wrong.append(f"level {level:+.2f} dB from the source, ffmpeg {usual:+.2f}")
        return wrong, f"{ours:.0f} dB from the source, ffmpeg {theirs:.0f}"
    return job
