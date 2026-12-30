#!/usr/bin/env python3
"""Measures MPEG-4 Part 2's tables with crafted pictures and an ffmpeg, and checks them against the
ones in `tables.rs` and `coefs.rs` beside this file.

A picture of one macroblock is written bit by bit. Every word a code could be is put where the code
belongs, with known codes after it, and the picture ffmpeg shows says what the word meant, or that it
meant nothing. The method is in `docs/observations/mpeg4-part2.md`. Takes a few seconds.
"""

import math
import pathlib
import re
import subprocess

HERE = pathlib.Path(__file__).parent


class Bits:
    """Bits being written."""

    def __init__(self):
        self.text = ""

    def put(self, value, count):
        self.text += format(value, f"0{count}b") if count else ""
        return self

    def raw(self, bits):
        self.text += bits.replace(" ", "")
        return self

    def unit(self, code):
        """The unit after start code `code`, stuffed with a zero and ones."""
        text = self.text + "0"
        text += "1" * (-len(text) % 8)
        return b"\0\0\1" + bytes([code]) + int(text, 2).to_bytes(len(text) // 8, "big")


def layer(weights=False):
    """The header of a stream of 16 by 16 samples at 25 pictures a second, of the first version."""
    b = Bits().put(0, 1).put(1, 8).put(0, 1).put(1, 4).put(0, 1).put(0, 2).put(1, 1)
    b.put(25, 16).raw("1 0 1").put(16, 13).raw("1").put(16, 13).raw("1")
    # Not interlaced, no overlapped motion, no sprite, 8 bits.
    b.raw("0 1 0 0").put(int(weights), 1).raw("0 0" if weights else "")
    # No complexity estimation, no packets, no partitions, not scalable.
    return b"\0\0\1\0" + b.raw("1 1 0 0").unit(0x20)


def picture(at, kind, quant, bits):
    """Picture `at` of the stream: an "I" or "P" whose one macroblock is `bits`."""
    b = Bits().put("IP".index(kind), 2)
    b.raw("10" if at and at % 25 == 0 else "0").raw("1").put(at % 25, 5).raw("1 1")
    b.raw("0" if kind == "P" else "").put(0, 3).put(quant, 5)
    return b.put(1, 3).raw(bits).unit(0xB6) if kind == "P" else b.raw(bits).unit(0xB6)


def shown(pictures, weights=False):
    """The planes ffmpeg makes of `pictures`, each a (kind, quantiser, bits)."""
    # Where bits are left over after a picture, ffmpeg takes a very short one after it for an empty one,
    # so zeros, which may come before any start code, make each longer.
    units = (picture(i, *p) + bytes(24) for i, p in enumerate(pictures))
    data = layer(weights) + b"".join(units)
    command = "ffmpeg -nostdin -v quiet -threads 1 -idct faani -f m4v -i - -fps_mode passthrough"
    out = subprocess.run([*command.split(), "-f", "rawvideo", "-"], input=data, capture_output=True)
    frames = [out.stdout[i : i + 384] for i in range(0, len(out.stdout), 384)]
    assert len(frames) == len(pictures), "ffmpeg left pictures out"
    return frames


BASIS = [
    [math.sqrt(1 / 8 if u == 0 else 1 / 4) * math.cos((2 * x + 1) * u * math.pi / 16) for x in range(8)]
    for u in range(8)
]


def spectrum(frame, line=0):
    """The coefficients, row by row, of the luma block at the left that starts at `line`."""
    p = [frame[(line + y) * 16 : (line + y) * 16 + 8] for y in range(8)]
    rows = [[sum(BASIS[u][x] * r[x] for x in range(8)) for u in range(8)] for r in p]
    return [sum(BASIS[v][y] * rows[y][u] for y in range(8)) for v in range(8) for u in range(8)]


def words(least, most):
    return [format(v, f"0{n}b") for n in range(least, most + 1) for v in range(1 << n)]


def signed(value, size):
    """A DC difference of `size` bits after its size: a negative one less one."""
    if size == 0:
        return ""
    low = value if value > 0 else value + (1 << size) - 1
    return format(low, f"0{size}b")


def zigzag():
    out = []
    for total in range(15):
        diagonal = [(total - u, u) for u in range(8) if 0 <= total - u < 8]
        out += diagonal if total % 2 == 0 else diagonal[::-1]
    return [8 * v + u for v, u in out]


ZIGZAG = zigzag()
# The macroblock type "intra, no chroma block has more than a DC term", that no block is predicted,
# and the pattern of no luma block and of the first alone; H.263's tables 7 and 12.
PLAIN, FIRST = "1 0 0011", "1 0 00010"


def dc_sizes():
    """The code of each size of a DC difference. A picture says the difference and takes it back, so a
    word is only taken for a size where the whole picture is as it should be."""
    luma, chroma = {0: "011"}, {0: "11"}
    # Those of no difference, tried first, are the ones a whole picture of them leaves grey.
    for table, is_luma in ((luma, True), (chroma, False)):
        found = {}
        for size in range(1, 9):
            step = 128 if size == 8 else (1 << (size - 1)) + (size > 2)
            tried = [w for w in words(1, 10) if not any(w.startswith(f) for f in found.values())]
            pictures = []
            for w in tried:
                up, down = w + signed(step, size), w + signed(-step, size)
                if is_luma:
                    bits = PLAIN + down + up + up + luma[0] + chroma[0] * 2
                else:
                    bits = PLAIN + luma[0] * 4 + up + down
                pictures.append(("I", 2, bits))
            above, below = min(255, 128 + step), 128 - step
            for w, f in zip(tried, shown(pictures)):
                if is_luma:
                    want = bytes([below] * 8 + [128] * 8) * 8 + bytes([128] * 256)
                else:
                    want = bytes([128] * 256 + [above] * 64 + [below] * 64)
                if f == want:
                    found[size] = w
                    break
        table.update(found)
    return luma, chroma


def escape(last, run, level):
    """A coefficient written as its values."""
    return f"0000011 11 {last} {run:06b} 1 {level & 4095:012b} 1".replace(" ", "")


def levels(frame, quant, intra):
    """The first block's levels by their place in the scan, or None where the picture isn't one that
    changed in that block alone."""
    if any(set(frame[r * 16 + 8 : r * 16 + 16]) != {128} for r in range(8)) or set(frame[128:]) != {128}:
        return None
    f = spectrum(frame)
    out = {}
    for place, at in enumerate(ZIGZAG):
        x = f[at] - (1024 if at == 0 else 0)
        if (intra and at == 0) or abs(x) < 0.6 * quant:
            continue
        # The other way round: twice the level and one, times the quantiser, less one if it is even.
        level = ((abs(x) + (quant % 2 == 0)) / quant - 1) / 2
        if abs(level - round(level)) > 0.3:
            return None
        out[place] = round(level) * (1 if x > 0 else -1)
    return out


GREY = ("I", 8, PLAIN + "011" * 4 + "11" * 2)


def coefficient_pictures(intra, quant, all_bits):
    """Each of `all_bits` as the first block of an intra macroblock or of an inter one."""
    if intra:
        rest = "011" * 3 + "11" * 2
        return shown([("I", quant, FIRST + "011" + b + rest) for b in all_bits])
    # Not skipped, inter, the first block only, no movement.
    pairs = [p for b in all_bits for p in (GREY, ("P", quant, "0 1 1011 11" + b))]
    return shown(pairs)[1::2]


def coefficient_codes(intra):
    """Every code of a coefficient. A word is one where a 0 after it gives a level and a 1 its
    negative, both alone (the block's last) and with a known coefficient after."""
    found = {}
    after = escape(1, 1, 3)
    for size in range(2, 13):
        tried = [
            w
            for w in words(size, size)
            if not any(w.startswith(f) for f in found) and not w.startswith("0000011")
        ]
        bits = [w + sign + rest for w in tried for rest in (after, "") for sign in "01"]
        frames = coefficient_pictures(intra, 8, bits)
        for i, w in enumerate(tried):
            got = [levels(f, 8, intra) for f in frames[4 * i : 4 * i + 4]]
            for last, (up, down) in enumerate((got[:2], got[2:])):
                if not up or not down or len(up) != 2 - last or up.keys() != down.keys():
                    continue
                first, *more = sorted(up)
                if up[first] <= 0 or down[first] != -up[first]:
                    continue
                if more and (more != [first + 2] or up[more[0]] != 3 or down[more[0]] != 3):
                    continue
                found[w] = (last, first - intra, up[first])
    return found


def scan(down):
    """The scan of a predicted intra block: from `down` the block above, or from the one beside it."""
    pictures = []
    for run in range(63):
        one = escape(1, run, 40)
        if down:
            # The third block, whose neighbour above isn't as the two before it.
            up, back = "0001" + signed(20, 5), "0001" + signed(-20, 5)
            bits = "1 1 00100" + up + back + back + one + "011" + "11" * 2
        else:
            bits = "1 1 00010" + "011" + one + "011" * 3 + "11" * 2
        pictures.append(("I", 2, bits))
    out = [0]
    for frame in shown(pictures):
        f = spectrum(frame, 8 if down else 0)
        out.append(max(range(1, 64), key=lambda at: abs(f[at])))
    assert sorted(out) == list(range(64))
    return out


def weights():
    """The weights of intra and inter blocks where a stream sends none."""
    # A level of 32 at quantiser 2 is worth 8 times its weight; an inter one 65 / 8 times.
    intra = [("I", 2, FIRST + "011" + escape(1, run, 32) + "011" * 3 + "11" * 2) for run in range(63)]
    inter = [p for run in range(64) for p in (GREY, ("P", 2, "0 1 1011 11" + escape(1, run, 32)))]
    out = [[8] + [0] * 63, [0] * 64]
    for at, f in zip(ZIGZAG[1:], shown(intra, True)):
        out[0][at] = round(spectrum(f)[at] / 8)
    for at, f in zip(ZIGZAG, shown(inter, True)[1::2]):
        out[1][at] = round((spectrum(f)[at] - (1024 if at == 0 else 0)) * 8 / 65)
    return out


def written(source, name):
    """What follows `name` in Rust `source`, up to the table's end."""
    start = source.index(f" {name}: ")
    return source[source.index("= [", start) : source.index("\n];", start)]


def codes(text):
    """A Rust table of codes, by code."""
    rows = re.findall(r'\("([01 ]+)", \(?([\d, ]+)\)', text)
    return {c.replace(" ", ""): tuple(int(v) for v in r.split(",")) for c, r in rows}


def main():
    source, coefs = (HERE.parent / "tables.rs").read_text(), (HERE / "coefs.rs").read_text()
    numbers = lambda name: [int(n) for n in re.findall(r"\d+", written(source, name))]
    luma, chroma = dc_sizes()
    checks = {
        "sizes of luma DC": ({w: (n,) for n, w in luma.items()}, codes(written(source, "LUMA_SIZE"))),
        "sizes of chroma DC": ({w: (n,) for n, w in chroma.items()}, codes(written(source, "CHROMA_SIZE"))),
        "intra coefficients": (coefficient_codes(True), codes(written(coefs, "INTRA"))),
        "inter coefficients": (coefficient_codes(False), codes(written(coefs, "INTER"))),
        "scans": (ZIGZAG + scan(True) + scan(False), numbers("SCAN")),
    }
    intra, inter = weights()
    checks["intra weights"] = (intra, numbers("INTRA_MATRIX"))
    checks["inter weights"] = (inter, numbers("INTER_MATRIX"))
    wrong = 0
    for name, (measured, held) in checks.items():
        same = measured == held
        wrong += not same
        print(f"{name}: {len(measured)} measured, {'all as held' if same else 'NOT as held'}")
        if not same and isinstance(held, dict):
            for w in sorted(measured.keys() | held.keys()):
                if measured.get(w) != held.get(w):
                    print(" ", w, "measured", measured.get(w), "held", held.get(w))
        elif not same:
            print("  measured", measured)
    raise SystemExit(wrong > 0)


if __name__ == "__main__":
    main()
