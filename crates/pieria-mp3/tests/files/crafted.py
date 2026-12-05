"""Writes the crafted test streams: what LAME doesn't make (intensity stereo, mixed blocks,
MPEG-2's intensity stereo) and the block type sequences it does, with random values, scale
factors and intensity positions, from the layout docs/observations/mp3-*.md record (the
frame writer in src/tables/lab.py). Standard library only.

    python3 crafted.py      (writes crafted-*.mp3 here)
"""

import os
import random
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "..", "src", "tables"))

from lab import Granule, Stream, encode_lines, encode_quad  # noqa: E402

# Long and short band layouts at the rates used, from scale.rs.
SCALE = open(os.path.join(HERE, "..", "..", "src", "tables", "scale.rs")).read()
ORDER = (44100, 48000, 32000, 22050, 24000, 16000, 11025, 12000, 8000)


def runs(name, c):
    text = open(os.path.join(HERE, "..", "..", "src", "tables", "lsf_intensity.rs" if
                             "INTENSITY" in name else "lsf.rs")).read()
    body = text.split(name + ":", 1)[1].split("= [", 1)[1].split("];", 1)[0]
    packed = [int(x, 16) for x in re.findall(r"0x([0-9a-f]+)", body)][c]
    out = []
    for i in range(4):
        run = (packed >> (16 * i)) & 0xFFFF
        out += [run >> 8] * (run & 0xFF)
    return out


def mpeg1_lengths(block_type, mixed, c):
    slen = [(0, 0), (0, 1), (0, 2), (0, 3), (3, 0), (1, 1), (1, 2), (1, 3), (2, 1), (2, 2),
            (2, 3), (3, 1), (3, 2), (3, 3), (4, 2), (4, 3)][c]
    name = {(0, 0): "MPEG1_LONG", (2, 0): "MPEG1_SHORT", (2, 1): "MPEG1_MIXED"}[
        (2 if block_type == 2 else 0, mixed)]
    which = [int(x) for x in re.findall(r"\d+", SCALE.split(name + ":", 1)[1].split("= [", 1)[1]
                                        .split("]", 1)[0])]
    return [slen[w - 1] for w in which]


def granule(rng, lsf, block_type, mixed, right_top=None, intensity_right=False, gain=None):
    """A granule with random scale factors and values; a right channel with intensity stereo
    has values only below line `right_top`."""
    if lsf:
        config = {(0, 0): "LONG", (2, 0): "SHORT", (2, 1): "MIXED"}[
            (2 if block_type == 2 else 0, mixed)]
        name = "LSF_%s%s" % (config, "_INTENSITY" if intensity_right else "")
        c = rng.randrange(512)
        lengths = runs(name, c)
    else:
        c = rng.randrange(16)
        lengths = mpeg1_lengths(block_type, mixed, c)
    part2 = []
    for n in lengths:
        # Intensity positions below 16 (where both decoders agree, mp3-stereo.md), the
        # largest of a length left out; scale factors anything.
        top = (1 << n) - 1
        v = rng.randrange(top + 1) if n else 0
        if intensity_right and n:
            v = rng.randrange(max(1, min(top, 15)))
        part2 += [(v >> (n - 1 - i)) & 1 for i in range(n)]
    pairs = rng.randrange(20, 200) if right_top is None else min(right_top, 400) // 2
    values = [rng.choice((0, 0, 0, 1, -1, 2, -2, 3, -5, 9)) for _ in range(2 * pairs)]
    bits = encode_lines(values, 15)
    if right_top is None:
        for _ in range(rng.randrange(8)):
            bits += encode_quad(0, [rng.choice((0, 0, 1, -1)) for _ in range(4)])
    fields = dict(big_values=pairs, scalefac_compress=c, global_gain=gain or rng.randrange(150, 168),
                  scalefac_scale=rng.randrange(2))
    if block_type:
        fields.update(block_type=block_type, mixed=mixed, tables=(15, 15),
                      subblock_gain=tuple(rng.randrange(3) for _ in range(3)))
    else:
        fields.update(tables=(15, 15, 15), region0=rng.randrange(8), region1=rng.randrange(6))
        if not lsf:
            fields["preflag"] = rng.randrange(2)
    return Granule(part2 + bits, **fields)


def stream(path, rate, sequence, intensity, seed):
    rng = random.Random(seed)
    s = Stream(rate, 2, mode=1, bitrate_index=14)
    lsf = s.lsf
    s.add_silence(1)
    per = 1 if lsf else 2
    for i in range(0, len(sequence) - per + 1, per):
        mode_extension = rng.choice((1, 3)) if intensity else rng.choice((0, 2))
        grs = []
        for bt, mixed in sequence[i:i + per]:
            left = granule(rng, lsf, bt, mixed)
            if intensity and mode_extension & 1:
                right = granule(rng, lsf, bt, mixed, right_top=rng.randrange(0, 300),
                                intensity_right=True)
            else:
                right = granule(rng, lsf, bt, mixed)
            grs.append([left, right])
        # scfsi only where both granules are long blocks, as encoders use it.
        longs = all(bt == 0 for bt, _ in sequence[i:i + per])
        s.add(grs, scfsi=[rng.randrange(2) * longs for _ in range(8)] if not lsf else None,
              mode_extension=mode_extension)
    s.add_silence(2)
    with open(path, "wb") as f:
        f.write(s.tobytes())


def main():
    switching = [(0, 0), (0, 0), (1, 0), (2, 0), (2, 0), (3, 0)] * 3
    mixed = [(2, 1)] * 12
    stream(os.path.join(HERE, "crafted-intensity.mp3"), 44100, [(0, 0)] * 12, True, 1)
    stream(os.path.join(HERE, "crafted-short-intensity.mp3"), 48000, switching, True, 2)
    stream(os.path.join(HERE, "crafted-mixed.mp3"), 44100, mixed, False, 3)
    stream(os.path.join(HERE, "crafted-lsf-intensity.mp3"), 22050, [(0, 0)] * 8, True, 4)
    stream(os.path.join(HERE, "crafted-lsf-switching.mp3"), 11025, switching[:12], False, 5)
    stream(os.path.join(HERE, "crafted-lsf-mixed.mp3"), 24000, mixed[:8], False, 6)


if __name__ == "__main__":
    main()
