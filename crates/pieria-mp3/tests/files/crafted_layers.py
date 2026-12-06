"""Writes crafted MPEG audio Layer I and Layer II streams, for what no encoder at hand makes:
Layer I (ffmpeg has no encoder for it), and Layer II's joint stereo and every scale factor
selection. Each frame gives random subbands random allocations, scale factors and codes, laid
out as docs/observations/mp2-layout.md records and with the tables measure_layers.py measured
(src/tables/layers.rs). Seeded, so it writes the same files each run. Standard library only;
run from this folder.
"""

import os
import random
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TABLES = os.path.join(HERE, "..", "..", "src", "tables")
sys.path.insert(0, TABLES)

from lab import Bits  # noqa: E402
from lab_layers import header  # noqa: E402

TEXT = open(os.path.join(TABLES, "layers.rs")).read()


def array(name):
    body = TEXT.split("static %s" % name, 1)[1].split("= [", 1)[1]
    return body


def bands(name):
    rows = re.findall(r"\((\d+), \[([\d, ]+)\]\)", array(name).split("];", 1)[0])
    return [(int(w), [int(x) for x in ids.split(",")]) for w, ids in rows]


CLASSES = [(int(a), int(b), c == "true") for a, b, c in
           re.findall(r"\((\d+), (\d+), (true|false)\)", array("CLASSES").split("];", 1)[0])]
SELECTION = [[int(x) for x in row.split(",")] for row in
             re.findall(r"\[([\d, ]+)\]", array("SELECTION").split(";", 1)[0])]
BOUNDS = [[int(x) for x in row.split(",")] for row in
          re.findall(r"\[([\d, ]+)\]", array("BOUNDS").split(";", 1)[0])]
LAYOUTS = {name: bands(name) for name in re.findall(r"static (LAYOUT_\d+|LAYER1_LAYOUT)", TEXT)}
# LAYER2_LAYOUT_OF[stereo][rate][index]: the layout 48 kHz stereo at index 14 uses.
LAYOUT_OF = [[[int(x) for x in row.split(",")] for row in re.findall(r"\[([\d, ]+)\]", part)]
             for part in array("LAYER2_LAYOUT_OF").split("];", 1)[0].split("    ],")[:2]]


def frame(layer, rate, index, length, layout, channels, mode, extension, rng):
    """One frame of random content: about two subbands in five allocated in each channel."""
    bound = BOUNDS[layer - 1][extension] if mode == 1 else 32
    alloc = [[0] * len(layout) for _ in range(channels)]
    bits = Bits()
    for sb, (width, ids) in enumerate(layout):
        for ch in range(channels):
            if sb >= bound and ch == 1:
                alloc[1][sb] = alloc[0][sb]
                continue
            # Among the first eight allocations, so a frame's codes fit in it.
            valid = [i for i, c in enumerate(ids[:1 << width]) if c][:8]
            pick = rng.choice(valid) if valid and rng.random() < 0.4 else 0
            alloc[ch][sb] = pick
            bits.put(pick, width)
    scales = {}
    chosen = {}
    if layer == 2:
        for sb in range(len(layout)):
            for ch in range(channels):
                if alloc[ch][sb]:
                    chosen[(ch, sb)] = rng.randrange(4)
                    bits.put(chosen[(ch, sb)], 2)
    for sb in range(len(layout)):
        for ch in range(channels):
            if not alloc[ch][sb]:
                continue
            count = 1 if layer == 1 else max(SELECTION[chosen[(ch, sb)]]) + 1
            # Scale factor 9 and up keeps AudioToolbox's 16-bit output from clipping.
            scales[(ch, sb)] = [rng.randrange(9, 63) for _ in range(count)]
            for s in scales[(ch, sb)]:
                bits.put(s, 6)
    per = 1 if layer == 1 else 3
    for _ in range(12):
        for sb, (width, ids) in enumerate(layout):
            for ch in range(channels):
                if not alloc[ch][sb] or (sb >= bound and ch == 1):
                    continue
                levels, code_bits, grouped = CLASSES[ids[alloc[ch][sb]]]
                if grouped:
                    code = sum(rng.randrange(levels) * levels ** i for i in range(3))
                    bits.put(code, code_bits)
                else:
                    for _ in range(per):
                        bits.put(rng.randrange(levels), code_bits)
    data = header(layer, rate, index, mode, extension).tobytes() + bits.tobytes()
    assert len(data) <= length, (len(data), length)
    return data + bytes(length - len(data))


def stream(path, layer, rate, index, length, layout, channels, frames, seed, joint=False):
    rng = random.Random(seed)
    out = bytearray()
    for n in range(frames):
        if channels == 1:
            mode, extension = 3, 0
        elif joint:
            mode, extension = 1, n % 4
        else:
            # One mode a stream: ffmpeg's reader takes a stream whose frames agree on it.
            mode, extension = 0, 0
        out += frame(layer, rate, index, length, layout, channels, mode, extension, rng)
    with open(os.path.join(HERE, path), "wb") as f:
        f.write(out)


def main():
    l1 = LAYOUTS["LAYER1_LAYOUT"]
    # Layer I: 48 kHz stereo at 448 kbit/s (448 bytes a frame), then joint stereo at every
    # bound; 24 kHz mono at 256 kbit/s (512 bytes).
    stream("crafted-layer1.mp1", 1, 48000, 14, 448, l1, 2, 24, 1)
    stream("crafted-layer1-joint.mp1", 1, 48000, 14, 448, l1, 2, 24, 2, joint=True)
    stream("crafted-layer1-lsf.mp1", 1, 24000, 14, 512, l1, 1, 24, 3)
    # Layer II joint stereo at every bound, 48 kHz at 384 kbit/s (1152 bytes a frame), with
    # the layout ffmpeg's encoder uses there.
    layout = LAYOUTS["LAYOUT_%d" % LAYOUT_OF[1][1][14]]
    stream("crafted-layer2-joint.mp2", 2, 48000, 14, 1152, layout, 2, 12, 4, joint=True)


if __name__ == "__main__":
    main()
