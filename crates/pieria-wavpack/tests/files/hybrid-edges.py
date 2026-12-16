"""Makes more hybrid test files, as hybrid.py makes its own and in its reference's format
(hybrid-edges.txt), for details its files leave out: correction files of blocks whose passes
include the cross-channel terms -1 and -2, correction files of 32-bit integers from
`--optimize-int32`, and lossy 32-bit integers that shift in ones
without sent bits, more than 8 of them, or 31 where a block holds the largest value
throughout. Needs `wavpack` and `wvunpack`; standard library only. Run from this folder:

    python3 hybrid-edges.py > hybrid-edges.txt

With `crafted`, it prints instead what `wvunpack -i` makes of crafted one-sample blocks
shifting in zeros, ones or duplicates, the tables of `src/block/hybrid/tests.rs`: the
residual, the 32-bit integer details, the sample; then for blocks with a header shift too, the
shift and the bits per sample before the sample; then for shifts as large as the sample's bits
or larger, the residual, the shift, the bits per sample and the sample.
"""

import importlib.util
import os
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("hybrid", os.path.join(HERE, "hybrid.py"))
hybrid = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(hybrid)

# name: (channels, bits, float, rate, samples, signal, encoder options), as in hybrid.py.
FILES = {
    # -h with -cc writes terms -1 and -2; -s0 -j0 leaves out shaping and mid/side.
    "hybrid-stereo16-cross": (2, 16, False, 44100, 2000, "mix", "-c3 -cc -s0 -j0 -h"),
    "hybrid-stereo16-cross-hh": (2, 16, False, 44100, 2000, "mix", "-c3 -cc -hh"),
    "hybrid-stereo24-cross": (2, 24, False, 48000, 2000, "noise", "-c6 -cc -h -s-0.5"),
    # The ramp of hybrid.py's "top" reaches the largest value at sample 2097, so the second
    # block holds it throughout: 31 ones shifted in below a residual of 0.
    "hybrid-mono32-held-top": (1, 32, False, 44100, 4200, "top", "-b15 --blocksize=2100"),
    # Low 12 bits all ones: 12 ones shifted in, no bits sent.
    "hybrid-stereo32-low-ones": (2, 32, False, 44100, 2000, "low-ones", "-b6"),
    "hybrid-mono32-low-ones": (1, 32, False, 44100, 2000, "low-ones", "-b10 -s0 -c"),
    # --optimize-int32 puts the correction file's sent bits in sub-block 0x2C.
    "hybrid-mono32-optimized": (1, 32, False, 44100, 2000, "float32", "-c3 -s-0.5 --optimize-int32"),
    "hybrid-stereo32-optimized": (2, 32, False, 44100, 2000, "mix", "-c4 --optimize-int32"),
}


def signal(kind, channels, n, rate, rng):
    """hybrid.py's signals; "low-ones", its "mix" with the low 12 bits of each 32-bit integer
    set; and "float32", its "mix" as 32-bit floats scaled by 2^31, 24 significant bits (hybrid.py
    scales by 2^31 - 1)."""
    if kind == "float32":
        frames = SIGNAL("mix", channels, n, rate, rng)
        return [[struct.unpack("<f", struct.pack("<f", x))[0] * 2**31 / 0x7FFFFFFF for x in frame]
                for frame in frames]
    if kind != "low-ones":
        return SIGNAL(kind, channels, n, rate, rng)
    frames = SIGNAL("mix", channels, n, rate, rng)
    return [[((round(x * 0x7FFFFFFF) & ~0xFFF) | 0xFFF) / 0x7FFFFFFF for x in frame]
            for frame in frames]


SIGNAL = hybrid.signal

_spec = importlib.util.spec_from_file_location("crafted", os.path.join(HERE, "hybrid-crafted.py"))
crafted = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(crafted)

CRAFTED = [(5, (0, 0, 4, 0)), (5, (0, 0, 12, 0)), (0, (0, 0, 16, 0)), (0, (0, 0, 31, 0)),
           (0, (0, 0, 32, 0)), (6, (0, 0, 9, 0)), (1, (0, 0, 0, 9)), (3, (0, 0, 0, 16)),
           (5, (0, 0, 0, 12)), (-1, (0, 0, 4, 0)), (-2, (0, 0, 12, 0)), (-6, (0, 0, 0, 12)),
           (-1, (0, 12, 0, 0)), (5, (4, 0, 12, 0)), (-1, (1, 0, 0, 12))]


def int32_block(value, info, shift=0, size=3):
    """A mono hybrid block of one residual, `value`, read whole (the bitrate word leaves no
    limit), with the 32-bit integer details `info`, the header's `shift`, bytes per sample less
    one `size` (3 for 32-bit) and no extra bitstream, as hybrid-crafted.py's int32 blocks."""
    c = crafted
    magnitude = ~value if value < 0 else value
    m0 = c.log_for(16 * (magnitude + 1))
    most = c.exp2s(m0) >> 4
    width = most.bit_length()
    extras = (1 << width) - most - 1
    w = c.Writer()
    w.count(0)
    if magnitude < extras:
        w.put(magnitude, width - 1)
    else:
        w.put((magnitude + extras) >> 1, width - 1)
        w.put((magnitude + extras) & 1, 1)
    w.put(int(value < 0), 1)
    flags = size | 1 << 8 | c.MONO | c.HYBRID | c.BITRATE | c.INITIAL | c.FINAL | 9 << 23 | \
        23 << 18 | shift << 13
    subs = [(2, b"\x06"), (3, b"\x00"), (4, b"\x00\x00"),
            (5, struct.pack("<3h", m0, 0x200, 0x200)), (6, struct.pack("<hH", 0x1000, 0xF000)),
            (9, bytes(info)), (0xA, w.bytes())]
    body = b"".join(c.sub(i, d) for i, d in subs)
    return b"wvpk" + struct.pack("<IHBBIIIII", len(body) + 24, 0x410, 0, 0, 1, 0, 1, flags,
                                 c.checksum([value & 0xFFFFFFFF])) + body


# Residual, 32-bit integer details, header shift and bytes per sample less one: the table of
# the header shift's test in `src/block/hybrid/tests.rs`.
CRAFTED_SHIFT = [(1, (0, 0, 8, 0), 8, 3), (5, (0, 0, 0, 9), 1, 3), (1, (0, 0, 4, 0), 4, 3),
                 (3, (0, 0, 0, 2), 3, 3), (-2, (0, 0, 4, 0), 4, 3), (0, (0, 0, 31, 0), 1, 3),
                 (1, (0, 0, 20, 0), 12, 3), (0x123, (0, 0, 0, 0), 24, 3), (1, (0, 0, 4, 0), 4, 1),
                 (0x1000, (0, 0, 0, 0), 4, 1), (-0x1001, (0, 0, 0, 0), 4, 1)]

# Shifts as large as the sample's bits or larger: the table of the test of those in
# `src/block/hybrid/tests.rs`, as residual, shift and bytes per sample less one.
CRAFTED_SHIFT_PAST = [(-1, 7, 0), (1, 7, 0), (-1, 8, 0), (5, 9, 0), (-0x41, 31, 0), (-1, 15, 1),
                      (5, 15, 1), (-1, 16, 1), (-3, 17, 1), (0x40, 24, 1), (-0x41, 31, 1),
                      (-1, 20, 2), (5, 20, 2), (0x40, 20, 2), (-0x41, 20, 2), (-1, 23, 2),
                      (-1, 24, 2), (1, 31, 2)]


def lossy(data, size=3):
    with tempfile.TemporaryDirectory() as d:
        path, out = os.path.join(d, "x.wv"), os.path.join(d, "x.raw")
        with open(path, "wb") as f:
            f.write(data)
        subprocess.run(["wvunpack", "-q", "-y", "-r", "-i", path, "-o", out], check=True,
                       capture_output=True)
        with open(out, "rb") as f:
            return int.from_bytes(f.read()[:size + 1], "little", signed=True)


if __name__ == "__main__":
    if sys.argv[1:] == ["crafted"]:
        for value, info in CRAFTED:
            print(value, list(info), hex(lossy(int32_block(value, info))))
        for value, info, shift, size in CRAFTED_SHIFT:
            block = int32_block(value, info, shift, size)
            print(value, list(info), shift, 8 * (size + 1), hex(lossy(block, size)))
        for value, shift, size in CRAFTED_SHIFT_PAST:
            sample = lossy(int32_block(value, (0, 0, 0, 0), shift, size), size)
            # 8-bit raw samples are unsigned: 0x80 is 0.
            sample = (sample + 0x80) & 0xFF if size == 0 else sample
            sample = sample - 0x100 if size == 0 and sample >= 0x80 else sample
            print(value, shift, 8 * (size + 1), hex(sample))
    else:
        hybrid.FILES = FILES
        hybrid.signal = signal
        hybrid.main()
