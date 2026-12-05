"""Reads MP3 files with the layout docs/observations/mp3-layout.md records and checks it holds:
every frame's length, and every frame's side information against its main data. Prints what it
saw. Standard library only.

    python3 observe.py FILE...
"""

import collections
import sys

from lab import BITRATES_1, BITRATES_2, RATES


class Reader:
    def __init__(self, data, pos=0):
        self.data = data
        self.pos = pos * 8

    def get(self, width):
        value = 0
        for _ in range(width):
            byte = self.data[self.pos >> 3]
            value = value * 2 + ((byte >> (7 - (self.pos & 7))) & 1)
            self.pos += 1
        return value


def skip_id3(data):
    if data[:3] == b"ID3":
        size = 0
        for b in data[6:10]:
            size = size * 128 + (b & 0x7F)
        return 10 + size
    return 0


def header(data, pos):
    r = Reader(data, pos)
    h = dict(sync=r.get(11), version=r.get(2), layer=r.get(2), protection=r.get(1),
             bitrate=r.get(4), rate_index=r.get(2), padding=r.get(1), private=r.get(1),
             mode=r.get(2), mode_extension=r.get(2), copyright=r.get(1), original=r.get(1),
             emphasis=r.get(2))
    if h["sync"] != 0x7FF or h["version"] == 1 or h["rate_index"] == 3 or h["bitrate"] in (0, 15):
        return None
    h["rate"] = RATES[(h["version"], h["rate_index"])]
    lsf = h["version"] != 3
    kbps = (BITRATES_2 if lsf else BITRATES_1)[h["bitrate"]]
    h["length"] = (72 if lsf else 144) * kbps * 1000 // h["rate"] + h["padding"]
    h["channels"] = 1 if h["mode"] == 3 else 2
    h["lsf"] = lsf
    return h


def side_info(data, pos, h):
    r = Reader(data, pos)
    lsf, nch = h["lsf"], h["channels"]
    s = dict(main_data_begin=r.get(8 if lsf else 9))
    r.get((1 if nch == 1 else 2) if lsf else (5 if nch == 1 else 3))
    s["scfsi"] = [] if lsf else [r.get(4) for _ in range(nch)]
    s["granules"] = []
    for _ in range(1 if lsf else 2):
        for _ in range(nch):
            g = dict(part2_3_length=r.get(12), big_values=r.get(9), global_gain=r.get(8),
                     scalefac_compress=r.get(9 if lsf else 4), window_switching=r.get(1))
            if g["window_switching"]:
                g.update(block_type=r.get(2), mixed=r.get(1),
                         tables=(r.get(5), r.get(5)), subblock_gain=(r.get(3), r.get(3), r.get(3)))
            else:
                g.update(block_type=0, mixed=0, tables=(r.get(5), r.get(5), r.get(5)),
                         region0=r.get(4), region1=r.get(3))
            g["preflag"] = 0 if lsf else r.get(1)
            g.update(scalefac_scale=r.get(1), count1table=r.get(1))
            s["granules"].append(g)
    s["length"] = (r.pos - pos * 8) // 8
    return s


def walk(data, seen):
    pos = skip_id3(data)
    frames = []
    while pos + 4 <= len(data):
        h = header(data, pos)
        if h is None:
            seen["stopped at non-frame bytes"] += 1
            break
        frames.append((pos, h))
        pos += h["length"]
    return frames


def check(path, seen):
    data = open(path, "rb").read()
    frames = walk(data, seen)
    stream_pos = 0
    prev_end = None
    for index, (pos, h) in enumerate(frames):
        seen["frames"] += 1
        key = (h["version"], h["layer"], h["protection"], h["mode"])
        seen["version/layer/protection/mode %s" % (key,)] += 1
        start = pos + 4 + (0 if h["protection"] else 2)
        s = side_info(data, start, h)
        if index == 0 and data[start + s["length"]:].lstrip(b"\0")[:4] in (b"Info", b"Xing"):
            seen["first frame holds an info tag"] += 1
            stream_pos = 0
            continue
        area = h["length"] - 4 - (0 if h["protection"] else 2) - s["length"]
        data_start = stream_pos - s["main_data_begin"]
        bits = sum(g["part2_3_length"] for g in s["granules"])
        if prev_end is not None:
            seen["gap to the frame's data, bytes %d" % (data_start - prev_end)] += 1
        if data_start < 0 and index > 1:
            seen["main data before the stream"] += 1
        if data_start + (bits + 7) // 8 > stream_pos + area:
            seen["main data past its frame"] += 1
        prev_end = data_start + (bits + 7) // 8
        stream_pos += area
        for g in s["granules"]:
            seen["big_values > 288"] += g["big_values"] > 288
            seen["block_type %d mixed %d" % (g["block_type"], g["mixed"])] += 1
            seen["window switching with block_type 0"] += g["window_switching"] and not g["block_type"]
            for t in g["tables"]:
                seen["table %02d" % t] += 1
        if h["mode"] == 1:
            seen["mode extension %d" % h["mode_extension"]] += 1
        if not h["lsf"]:
            for f in s["scfsi"]:
                seen["scfsi %s" % format(f, "04b")] += 1
    return frames


def main():
    seen = collections.Counter()
    for path in sys.argv[1:]:
        check(path, seen)
    for key in sorted(seen):
        print("%-50s %d" % (key, seen[key]))


if __name__ == "__main__":
    main()
