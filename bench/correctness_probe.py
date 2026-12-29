"""Compares Pieria's report of a file with ffprobe's, field by field where both give one."""
import json

CONTAINERS = {"matroska": "matroska", "webm": "webm", "mp4": "mp4", "quicktime": "mov", "mpegts": "mpegts",
              "mpegps": "mpeg", "ogg": "ogg", "avi": "avi", "asf": "asf", "flac": "flac",
              "wave": "wav", "aiff": "aiff", "wavpack": "wv", "ape": "ape", "musepack": "mpc8", "mp3": "mp3", "adts": "aac",
              "ac3": "ac3", "eac3": "eac3", "dts": "dts", "truehd": "truehd"}
CODECS = {"mpeg4part2": "mpeg4", "pgs": "hdmv_pgs_subtitle", "dvbsub": "dvb_subtitle",
          "vobsub": "dvd_subtitle", "movtext": "mov_text", "mpeg2video": "mpeg2video", "ssa": "ass"}
# One bit a speaker, as the report's masks have them (ETSI TS 103 491, table B-5).
# A lone surround pair, back or side, is the plain one (docs/observations/channel-layouts.md).
SPEAKER_BITS = {"FC": 0, "FL": 1, "FR": 2, "LS": 3, "RS": 4, "LFE": 5, "BC": 6, "BL": 7, "BR": 8,
                "SL": 9, "SR": 10}
LAYOUTS = {"mono": "FC", "stereo": "FL FR", "2.1": "FL FR LFE", "3.0": "FL FR FC",
           "4.0": "FL FR FC BC", "quad": "FL FR LS RS", "quad(side)": "FL FR LS RS",
           "5.0": "FL FR FC LS RS", "5.0(side)": "FL FR FC LS RS", "5.1": "FL FR FC LFE LS RS",
           "5.1(side)": "FL FR FC LFE LS RS", "6.1": "FL FR FC LFE BC LS RS",
           "6.1(back)": "FL FR FC LFE BC LS RS", "7.1": "FL FR FC LFE BL BR SL SR"}
COLOURS = {"color_primaries": ("primaries", {"bt709": 1, "bt470m": 4, "bt470bg": 5, "smpte170m": 6, "bt2020": 9}),
           "color_transfer": ("transfer", {"bt709": 1, "smpte170m": 6, "smpte2084": 16, "arib-std-b67": 18,
                                           "bt470bg": 5}),
           "color_space": ("matrix", {"gbr": 0, "bt709": 1, "bt470bg": 5, "smpte170m": 6, "bt2020nc": 9})}
AUDIO_PROFILES = {"aac_lc": "LC", "he_aac": "HE-AAC", "he_aac_v2": "HE-AACv2", "dts": "DTS"}
NO_VALUE = object()


def close(one, two, apart):
    return abs(float(one) - float(two)) <= apart


class Facts:
    """Gathers what differs, and what ffprobe gives and Pieria doesn't."""

    def __init__(self):
        self.wrong, self.missing = [], []

    def same(self, name, mine, other, apart=None):
        if other in (None, "", "unknown", "N/A", "0/0", NO_VALUE):
            return
        if mine is None:
            self.missing.append(name)
        elif not (close(mine, other, apart) if apart is not None else mine == other):
            self.wrong.append(f"{name} {mine}, ffprobe {other}")


def fraction(text):
    if not text or "/" not in text.replace(":", "/"):
        return None
    top, bottom = (int(n) for n in text.replace(":", "/").split("/"))
    return [top, bottom] if top and bottom else None


def mirrors(matrix):
    """Whether a display matrix, as ffprobe prints it, shows a mirror image."""
    a, b, _, c, d = [int(n) for n in matrix.split() if ":" not in n][:5]
    return a * d < b * c


def video(facts, at, mine, other, sided):
    facts.same(f"{at} width", mine["width"], other.get("width"))
    facts.same(f"{at} height", mine["height"], other.get("height"))
    shape = fraction(other.get("sample_aspect_ratio"))
    if shape and shape != [1, 1] or mine["sample_aspect_ratio"] not in (None, [1, 1]):
        facts.same(f"{at} sample shape", mine["sample_aspect_ratio"] or [1, 1], shape or [1, 1])
    for name, their in (("frame_rate", "r_frame_rate"), ("average_frame_rate", "avg_frame_rate")):
        rate, theirs = mine[name], fraction(other.get(their))
        if theirs:
            facts.same(f"{at} {their}", rate and rate[0] / rate[1], theirs[0] / theirs[1], 0.0005)
    if other.get("profile") and mine["profile_name"]:
        facts.same(f"{at} profile", mine["profile_name"].lower(),
                   {"Rext": "Format range extensions"}.get(other["profile"], other["profile"]).lower())
    if other.get("level", -99) > 0:
        facts.same(f"{at} level", mine["level"], other["level"])
    form = other.get("pix_fmt") or ""
    if form:
        depth = 12 if "12" in form.replace("nv12", "") else 10 if "10" in form else 8
        facts.same(f"{at} depth", mine["bit_depth"], depth)
        chroma = next((c for c in ("420", "422", "444") if c in form), None)
        facts.same(f"{at} chroma", mine["chroma"], f"yuv{chroma}" if chroma else "monochrome")
    colour = mine["colour"] or {}
    for name, (ours, numbers) in COLOURS.items():
        their = other.get(name)
        if their in (None, "unknown"):
            if colour.get(ours) not in (None, 2):
                facts.wrong.append(f"{at} {name} {colour[ours]}, ffprobe none")
        else:
            facts.same(f"{at} {name}", colour.get(ours), numbers.get(their, their))
    if other.get("color_range") in ("tv", "pc"):
        facts.same(f"{at} range", colour.get("full_range"), other["color_range"] == "pc")
    if other.get("field_order") not in (None, "unknown"):
        facts.same(f"{at} interlaced", mine["interlaced"], other["field_order"] != "progressive")
    facts.same(f"{at} reorder", mine["reorder_frames"], other.get("has_b_frames"))
    turned = next((data for data in sided if "rotation" in data), None)
    shown = [mine["rotation"], mine["mirrored"]]
    theirs = [turned["rotation"], mirrors(turned["displaymatrix"])] if turned else [None, False]
    if shown != theirs:
        facts.wrong.append(f"{at} rotation and mirroring {shown}, ffprobe {theirs}")
    for data in sided:
        if any(data.get(f"crop_{side}") for side in ("top", "bottom", "left", "right")):
            facts.missing.append(f"{at} cropping")


def audio(facts, at, mine, other):
    facts.same(f"{at} rate", mine["sample_rate"] and str(mine["sample_rate"]), other.get("sample_rate"))
    facts.same(f"{at} channels", mine["channels"], other.get("channels"))
    layout = other.get("channel_layout")
    if layout in LAYOUTS:
        mask = sum(1 << SPEAKER_BITS[s] for s in LAYOUTS[layout].split())
        facts.same(f"{at} speakers", mine["speakers"], mask)
    depth = int(other.get("bits_per_raw_sample") or 0)
    if depth:
        facts.same(f"{at} depth", mine["bit_depth"], depth)
    if other.get("profile") in AUDIO_PROFILES.values():
        facts.same(f"{at} profile", AUDIO_PROFILES.get(mine["profile"], mine["profile"]), other["profile"])


def compare(mine, other):
    facts = Facts()
    form = other["format"]
    if CONTAINERS.get(mine["container"]) not in form["format_name"].split(","):
        facts.wrong.append(f"container {mine['container']}, ffprobe {form['format_name']}")
    for name, key in (("duration", "duration_ns"), ("start", "start_ns")):
        their = form.get("duration" if name == "duration" else "start_time")
        facts.same(name, mine[key] is not None and mine[key] / 1e9 if mine[key] is not None else None,
                   their, 0.0015)
    if mine["bit_rate"] is not None and form.get("bit_rate"):
        facts.same("bit_rate", mine["bit_rate"], form["bit_rate"], int(form["bit_rate"]) * 0.002)
    pictures = [s for s in other["streams"] if s["disposition"]["attached_pic"]]
    attached = [s for s in other["streams"] if s["codec_type"] == "attachment"] + pictures
    streams = [s for s in other["streams"] if s not in attached]
    if len(streams) != len(mine["streams"]):
        facts.wrong.append(f"{len(mine['streams'])} streams, ffprobe {len(streams)}")
    if len(attached) != len(mine["attachments"]):
        facts.wrong.append(f"{len(mine['attachments'])} attachments, ffprobe {len(attached)}")
    kinds = {"other": "data"}
    order = [(kinds.get(s["details"]["kind"], s["details"]["kind"])) for s in mine["streams"]]
    if order != [s["codec_type"] for s in streams] and sorted(order) == sorted(s["codec_type"] for s in streams):
        facts.wrong.append("streams in another order")
        streams.sort(key=lambda s: s["codec_type"])
        mine["streams"].sort(key=lambda s: kinds.get(s["details"]["kind"], s["details"]["kind"]))
    for one, two in zip(mine["streams"], streams):
        stream(facts, one, two)
    if len(mine["chapters"]) != len(other["chapters"]):
        facts.wrong.append(f"{len(mine['chapters'])} chapters, ffprobe {len(other['chapters'])}")
    for n, (one, two) in enumerate(zip(mine["chapters"], other["chapters"])):
        facts.same(f"chapter {n} start", one["start_ns"] / 1e9, two["start_time"], 0.0015)
        facts.same(f"chapter {n} end", one["end_ns"] and one["end_ns"] / 1e9, two["end_time"], 0.0015)
        facts.same(f"chapter {n} title", one["title"], two.get("tags", {}).get("title"))
    tags(facts, mine["tags"], form.get("tags") or (streams[0].get("tags", {}) if mine["container"] == "ogg" else {}))
    return facts


def stream(facts, one, two):
    at = f"{two['index']}:{two['codec_type']}"
    codec = one["codec"] if isinstance(one["codec"], str) else next(iter(one["codec"].values()))
    their = two.get("codec_name", "unknown")
    if not (codec == "pcm" and their.startswith("pcm_")):
        facts.same(f"{at} codec", CODECS.get(codec, codec), their)
    if two.get("id"):
        facts.same(f"{at} id", one["id"], int(two["id"], 16))
    tag = two.get("tags", {})
    language = tag.get("language")
    if language != "und":
        facts.same(f"{at} language", one["language"], language)
    if one["language"] and language in (None, "und"):
        facts.wrong.append(f"{at} language {one['language']}, ffprobe none")
    facts.same(f"{at} title", one["title"], tag.get("title"))
    marks = two["disposition"]
    for name, their in (("default", "default"), ("forced", "forced"), ("hearing_impaired",) * 2,
                        ("visual_impaired",) * 2, ("commentary", "comment")):
        if bool(one[name]) != bool(marks[their]):
            facts.wrong.append(f"{at} {name} {one[name]}, ffprobe {marks[their]}")
    length = tag.get("DURATION")
    if length:
        hours, minutes, seconds = length.split(":")
        length = int(hours) * 3600 + int(minutes) * 60 + float(seconds)
    facts.same(f"{at} duration", one["duration_ns"] and one["duration_ns"] / 1e9,
               length or two.get("duration"), 0.0015)
    if two.get("bit_rate"):
        facts.same(f"{at} bit_rate", one["bit_rate"], two["bit_rate"], int(two["bit_rate"]) * 0.002)
    details = one["details"]
    if details["kind"] == two["codec_type"] == "video":
        video(facts, at, details, two, two.get("side_data_list", []))
    elif details["kind"] == two["codec_type"] == "audio":
        audio(facts, at, details, two)


def tags(facts, mine, other):
    # What names the writer or the container's brand isn't a tag of the work.
    skipped = ("encoder", "duration", "encoded_by", "software", "major_brand", "minor_version",
               "compatible_brands", "creation_time")
    mine = {name: value for name, value in mine.items() if name.lower() not in skipped}
    theirs = {k.lower(): v for k, v in other.items() if k.lower() not in skipped}
    for name in sorted(set(theirs) | set(mine)):
        if name not in mine:
            facts.wrong.append(f"no tag {name}")
        elif name not in theirs:
            facts.wrong.append(f"tag {name}, ffprobe none")
        elif mine[name] != theirs[name]:
            facts.wrong.append(f"tag {name} {mine[name]!r}, ffprobe {theirs[name]!r}")


def run(tools, file, folder):
    mine = tools.ours("probe", file)
    other = json.loads(tools.theirs(tools.ffprobe, "-show_format", "-show_streams", "-show_chapters",
                                    "-of", "json", file).stdout or b"{}")
    if mine.returncode:
        return tools.refused(mine), ""
    facts = compare(json.loads(mine.stdout), other)
    return facts.wrong, "; ".join(f"no {m}" for m in facts.missing)
