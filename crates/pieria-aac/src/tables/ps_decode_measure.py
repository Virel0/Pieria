"""Writes the parametric stereo decoder tests' files: crafted HE-AACv2 streams whose frames
cover what ffmpeg carries between frames, and ffmpeg's decode of each, as a black box.

    python3 ps_decode_measure.py

docs/observations/aac-ps-decode.md records what the streams showed. Each stream is a 16000 Hz
mono core of random lines with SBR reaching subband 63 at its least energy, its SBR data
carrying the parametric stereo bits each frame's plan gives:

- a: frames without parametric stereo data after frames of one, two and four envelopes, coded
  borders with an appended envelope, a frame of none, and the first frame; a refused frame
  followed by one without data, then a header.
- b: refusals of each kind (an IID value out of range in a frame of one and of four envelopes,
  falling borders, IID mode 6), the headerless frames after them read but not mixed, IPD and
  OPD turned on and off by them, and the header after.
- c: grid changes between 20 and 34 bands followed by frames without data, a stream whose
  first frame is on 34 bands, frames without SBR data and SBR data refused for a level below
  0, an SBR header narrowing the range, and parametric stereo starting late.
- late: four frames without parametric stereo data, then frames with it.
- r0: a random plan of 16 frames mixing all of the above.
- d: a frame of no envelopes refused for the value it holds after its extension turned IPD
  and OPD on; refused headers moving to 34 bands and back, the headerless frames after each
  coded for them, and headers that keep the grid those frames moved to.
- e: a frame read past its extension before a header moving to 20 bands, a header with IID
  and ICC off after 34 bands, and an ICC mode of 6 with a headerless frame after it that reads
  past its end.

Parametric stereo is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or
from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only; it
takes under a minute.
"""

import array
import os
import random

import ps_decorrelate_measure as dc
import ps_hybrid_measure as hm
import ps_layout_measure as lm
import ps_mix_measure as mm
import ps_probe as pp
import sbr_decode_measure as dm
import sbr_probe as sp
from probe import adts

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = os.path.join(HERE, "..", "..", "tests", "files")
# A narrower SBR range, from subband 32 to below 63, for a header that narrows it.
NARROW_TOP = hm.header_at(mm.RATE, start=15, stop=5, nb=1, lb=2, lg=3, interp=1, smooth=1)
H = (1, 1, True)
# The files keep every 16th sample of ffmpeg's two channels.
DECIMATE = 16
REFUSALS = {
    # No header, class 0 of one envelope, a coarse IID value of 8.
    "iid1": "0" + "001" + "0" + lm.B["PS_IID_COARSE_FREQUENCY"][8] + "0" * 40,
    # No header, class 0 of four envelopes, the same value in the first.
    "iid4": "0" + "011" + "0" + lm.B["PS_IID_COARSE_FREQUENCY"][8] + "0" * 40,
    # No header, class 1 of three envelopes, borders 20, 3, 24.
    "border3": "0" + "110" + "10100" + "00011" + "11000" + "0" * 40,
    # A header with IID mode 6, refused before the envelope count.
    "mode6": "1" + "1110" + "0" + "0" + "0" + "01" + "0" * 40,
}
# A header with IID mode 1 and ICC mode 6, refused at the ICC mode.
ICC6 = "1" + "1001" + "1110" + "0" * 40
# One envelope of fine IID values of 12 in 20 bands, ICC 0, IPD and OPD turned off, under a
# header of IID and ICC mode 4 with the extension: out of range for a coarse mode.
FINE12 = mm.ps_bits([([12] * 20, [0] * 20)], 4, 4, False, None, mm.phases_off(), True)
# A header of IID mode 0, ICC off, with the extension, a frame of no envelopes, and IPD and
# OPD turned on: refused for holding FINE12's values.
HELD = mm.ps_bits([], 0, None, True, None, mm.phase_ext([]), True)


def refused_header(modes):
    """A header of `modes` and one envelope whose first IID value is out of range."""
    iid, icc, extension = modes
    book = lm.B["PS_IID_%s_FREQUENCY" % ("FINE" if iid >= 3 else "COARSE")]
    return lm_header(modes) + "0" + book[16 if iid >= 3 else 8] + "0" * 40


def lm_header(modes):
    """A header of `modes`, class 0 of one envelope."""
    iid, icc, extension = modes
    return pp.header(iid, icc, int(extension), 0, 1)


def say(*parts):
    print(*parts, flush=True)


def sbr_bits(ps, header, first, refused=False):
    """One frame's SBR data for `header`, its extended data holding parametric stereo bits
    `ps` (None: none); `refused` codes a level below 0, which ffmpeg refuses."""
    if not refused:
        return hm.sbr_bits(ps, header, first, 30, 20)
    c = dm.channel(header, dm.grid(0, 1), [[0] + [-1] * (header.nh - 1)], [[20] * header.nq])
    s = dm.mono(c, header.bits if first else None)
    if ps is None:
        return s
    body = "10" + ps
    body += "0" * (-len(body) % 8)
    n = len(body) // 8
    return s[:-1] + "1" + (format(n, "04b") if n < 15 else "1111" + format(n - 15, "08b")) + body


def frames_of(plan, seed):
    """Parametric stereo bits per step of a plan: mm.sequence's steps, 'none' (no data),
    ('refuse', kind), ('refuse', modes) for a refused header the frames after it are coded
    for, and fixed bits."""
    def placeholder(s):
        if isinstance(s, str) and s != "none":
            return "none"
        if isinstance(s, tuple) and s[0] == "refuse":
            return (s[1], 1, None) if isinstance(s[1], tuple) else "none"
        return s
    bits = mm.sequence(random.Random(seed), [placeholder(s) for s in plan])
    for i, s in enumerate(plan):
        if isinstance(s, str) and s != "none":
            bits[i] = s
        elif isinstance(s, tuple) and s[0] == "refuse":
            bits[i] = refused_header(s[1]) if isinstance(s[1], tuple) else REFUSALS[s[1]]
    return bits


def stream(bits, seed, sbr=None):
    """ADTS frames of random cores with SBR data carrying `bits`. `sbr` gives per frame what
    the SBR data is: 'header' (with an SBR header), 'plain', 'absent' (no SBR data),
    'refused', or 'narrow' (a header narrowing the range); the first frame has a header."""
    sbr = sbr or {}
    cores = mm.random_cores(len(bits), 6100 + seed)
    out = []
    for i, (x, ps) in enumerate(zip(cores, bits)):
        kind = sbr.get(i, "header" if i == 0 else "plain")
        if kind != "absent":
            header = NARROW_TOP if kind == "narrow" else mm.WIDE
            first = kind in ("header", "narrow")
            sp.fill(x, sbr_bits(ps, header, first, kind == "refused"))
        x.put(7, 3)
        out.append(adts(x.bytes(), mm.RATE))
    return b"".join(out)


PLANS = {
    "a": ([(H, 2, "read"), "none", (None, 4, "read"), "none", "none", (None, [5, 20], "read"),
           "none", (None, [9, 31], "read"), "none", (None, 0, "read"), "none", (None, 1, "read"),
           ("refuse", "iid1"), "none", (H, 2, "read"), (None, 1, "read")], {}),
    "b": ([(H, 2, "read"), (None, 1, "off"), ("refuse", "iid4"), (None, 2, "read"),
           (H, 1, None), (None, [12], "read"), ("refuse", "mode6"), (None, 4, "off"),
           (None, [12], "read"), ((0, 1, True), [5, 13, 23], "off"), ("refuse", "border3"),
           (None, 0, "read"), "none", ((2, 2, True), [22, 29, 30], "read"),
           (None, 1, "read"), (None, 2, "read")], {}),
    "c": ([((5, 1, True), 2, "read"), "none", (None, 1, "read"), ((1, 1, True), 2, "read"),
           "none", "none", (None, 2, "read"), (None, 1, "read"), (None, 1, "read"),
           (None, 2, "read"), (None, 1, "read"), (None, 1, "read"), (None, 2, "read"),
           (None, 1, "read"), (None, 1, "read"), (None, 1, "read")],
          {7: "absent", 8: "absent", 9: "plain", 10: "header", 11: "refused", 12: "plain",
           13: "header", 14: "narrow"}),
    "d": ([((4, 4, True), 1, "read"), FINE12, HELD, ((0, None, False), [1, 7], None),
           (None, 2, None), ("refuse", (2, 2, True)), (None, 1, "read"), (None, 2, "read"),
           ((2, 2, True), 2, "read"), (None, 1, "read"), ("refuse", (1, 1, True)),
           (None, 1, "read"), ((1, 1, True), 2, "read"), ("refuse", (5, 2, True)),
           (None, [4, 20], "read"), ((1, 4, True), 2, "read")], {}),
    "e": ([((2, 3, True), [8], "off"), (None, [7, 8], None), ((None, 1, False), [5, 6], None),
           (None, 1, None), ((2, 2, True), 2, "read"), ((None, None, True), 1, "read"),
           (None, 2, "read"), ((1, 1, True), 1, "read"), ((0, None, False), [0, 5], None),
           (None, 4, None), ICC6, (None, [2, 15], None),
           ((1, 2, True), [4, 11], "off"), (None, 2, "read"), (None, 1, "read"),
           (None, 2, "read")], {}),
}
LATE = ([None] * 4 + [(H, 2, "read"), (None, 1, "read"), (None, 4, "read")]
        + [(None, 1, "read")] * 9)


def random_plan(rng, n):
    """A random plan of n frames: headers of every mode, envelopes of every shape, frames
    without data, and refusals."""
    out, extension = [], True
    for i in range(n):
        r = rng.random()
        head = None
        if i == 0 or r < 0.15:
            iid = rng.choice([0, 1, 2, 3, 4, 5, None])
            icc = rng.choice([0, 1, 2, 3, 4, 5] + ([None] if iid is not None else []))
            extension = rng.random() < 0.7
            head = (iid, icc, extension)
        if i > 0 and r > 0.85:
            out.append("none")
            continue
        if i > 0 and r > 0.78:
            out.append(("refuse", rng.choice(sorted(REFUSALS))))
            continue
        shape = rng.choice([0, 1, 2, 4, [rng.randint(0, 31)], sorted(rng.sample(range(32), 2)),
                            sorted(rng.sample(range(32), 3))])
        ext = rng.choice(["read", "read", "off"]) if extension else None
        out.append((head, shape, ext))
    return out


def write(name, data):
    left, right = dc.decode(data)
    n = len(left) // 2048
    with open(os.path.join(FILES, "ps-decode-%s.aac" % name), "wb") as f:
        f.write(data)
    span = range(0, 2048 * n, DECIMATE)
    with open(os.path.join(FILES, "ps-decode-%s-ffmpeg.f32" % name), "wb") as f:
        f.write(array.array("f", (c[i] for i in span for c in (left, right))).tobytes())
    say("ps-decode-%s: %d frames, peak %.3f" % (name, n, max(abs(v) for c in (left, right)
                                                                for v in c)))


def main():
    for name, (plan, sbr) in PLANS.items():
        write(name, stream(frames_of(plan, 70 + ord(name)), 70 + ord(name), sbr))
    write("late", stream([None] * 4 + frames_of(LATE[4:], 5), 5))
    plan = random_plan(random.Random(9000), 16)
    write("r0", stream(frames_of(plan, 9100), 9100))


if __name__ == "__main__":
    main()
