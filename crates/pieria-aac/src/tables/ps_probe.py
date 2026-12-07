"""Crafting HE-AACv2 frames, a mono SBR stream whose SBR data carries parametric stereo, and
decoding them with ffmpeg as a black box. Used by ps_books_measure.py and ps_layout_measure.py;
standard library only.

The frames are those of sbr_decode_measure.py: a 24000 Hz core of lines of 1 or -1, signs drawn
per frame, then SBR data in a fill element (start 8, stop 8, one envelope a frame, no
smoothing), its extended data holding parametric stereo: the 2-bit extension ID 2, then the
bits under test, padded to whole bytes. ffmpeg decodes such a stream to two channels.

Readouts work on the output's spectrum in 64 equal bands of 375 Hz, which are the QMF
subbands parametric stereo works in (aac-sbr-qmf.md): band k is subband k.
"""

import array
import cmath
import math
import os
import re
import subprocess
import tempfile

import sbr_decode_measure as dm
import sbr_probe as sp

FFMPEG = sp.FFMPEG
TMP = tempfile.mkdtemp()
HEADER = dm.Header(start=8, stop=8, nb=1, lb=2, lg=3, interp=1, smooth=1)
FRAME = 2048
# Frames whose output has settled: parametric stereo's output starts from nothing in the first
# frame and reaches each frame's values within the next.
STEADY = 5
# Subbands inside the last parameter band of the 20-band setups (subbands 35 and up), below
# SBR's top: values that hold in every band there read the same as the last band's.
TOP = range(36, 40)
# Subbands inside the range phase differences reach in the 20-band setups.
LOW = range(1, 6)
_CACHE = {}


def sbr(ps, header=True, pad="0", count=None):
    """One frame's SBR data whose extended data holds ID 2 then the bits `ps` (None: no
    extended data), padded with `pad` to whole bytes. `count` overrides the byte count."""
    c = dm.channel(HEADER, dm.grid(0, 1), [[30] * HEADER.nh], [[20] * HEADER.nq])
    s = dm.mono(c, HEADER.bits if header else None)
    if ps is None:
        return s
    body = "10" + ps
    body += pad * (-len(body) % 8)
    n = len(body) // 8 if count is None else count
    return s[:-1] + "1" + (format(n, "04b") if n < 15 else "1111" + format(n - 15, "08b")) + body


def decode(frames, pad="0"):
    """ffmpeg's output for frames of parametric stereo bits (None: no extended data): the raw
    bytes of its two channels, interleaved 32-bit floats, and what it said, without the lines
    every such stream gives."""
    data = dm.stream([sbr(p, i == 0, pad) for i, p in enumerate(frames)], 1)
    if data not in _CACHE:
        path = os.path.join(TMP, "in.aac")
        with open(path, "wb") as f:
            f.write(data)
        p = subprocess.run([FFMPEG, "-hide_banner", "-loglevel", "error", "-c:a", "aac", "-f",
                            "aac", "-i", path, "-f", "f32le", "-"], capture_output=True)
        said = sorted({line.split("] ", 1)[-1].strip() for line in p.stderr.decode().splitlines()}
                      - {"ChannelElement 1.0 missing", "Treating HE-AAC mono as stereo."})
        said = [m for m in said if not m.startswith("Last message repeated")]
        _CACHE[data] = (p.stdout, said)
    return _CACHE[data]


def audiotoolbox(frames):
    """AudioToolbox's output (through afconvert) for frames of parametric stereo bits, as raw
    bytes, or None if it gave none."""
    data = dm.stream([sbr(p, i == 0) for i, p in enumerate(frames)], 1)
    src, dst = os.path.join(TMP, "at.aac"), os.path.join(TMP, "at.wav")
    with open(src, "wb") as f:
        f.write(data)
    if os.path.exists(dst):
        os.unlink(dst)
    subprocess.run([sp.AFCONVERT, "-f", "WAVE", "-d", "LEF32", src, dst], capture_output=True)
    if not os.path.exists(dst):
        return None
    with open(dst, "rb") as f:
        return f.read()


REFUSALS = ("Expected to read", "illegal", "is reserved", "overflow", "non monotone")


def refused(said):
    return any(r in s for s in said for r in REFUSALS)


def complete(frames_of):
    """Whether bits whose frames `frames_of(pad)` gives are read to their end: two decodes
    whose padding differs give the same samples, and ffmpeg refuses neither. The result is
    "complete", "illegal" when ffmpeg refused both for their values, or "other"."""
    a, sa = decode(frames_of("0"), "0")
    b, sb = decode(frames_of("1"), "1")
    if a == b and not refused(sa) and not refused(sb):
        return "complete"
    if all(any("illegal" in s for s in said) for said in (sa, sb)):
        return "illegal"
    return "other"


def channels(raw):
    a = array.array("f")
    a.frombytes(raw[: len(raw) // 4 * 4])
    return list(a[0::2]), list(a[1::2])


def spectrum(y, frame):
    n = FRAME
    seg = (y[FRAME * frame: FRAME * frame + n] + [0.0] * n)[:n]
    return sp.fft([a * b for a, b in zip(seg, sp.window(n))])


def bins(subbands):
    per = FRAME // 128
    return [k * per + j for k in subbands for j in range(per // 4, per - per // 4)]


def level(raw, frames, subbands=TOP):
    """The left-to-right level difference in dB in `subbands`, over the frames given."""
    left, right = channels(raw)
    el = er = 0.0
    for f in frames:
        sl, sr = spectrum(left, f), spectrum(right, f)
        el += sum(abs(sl[i]) ** 2 for i in bins(subbands))
        er += sum(abs(sr[i]) ** 2 for i in bins(subbands))
    return 10 * math.log10(el / er)


def share(raw, mono, frames, subbands=TOP):
    """How much of the mono signal the two channels' mean holds in `subbands`: the real part of
    their cross-spectrum over the mono signal's energy."""
    left, right = channels(raw)
    m = channels(mono)[0]
    num = den = 0.0
    for f in frames:
        sl, sr, sm = spectrum(left, f), spectrum(right, f), spectrum(m, f)
        for i in bins(subbands):
            num += ((sl[i] + sr[i]) / 2 * sm[i].conjugate()).real
            den += abs(sm[i]) ** 2
    return num / den


def phase(raw, mono, frames, kind, subbands=LOW):
    """The phase, in eighths of a turn, of the left channel against the right (kind "ipd") or
    against the mono signal (kind "opd") in `subbands`."""
    left, right = channels(raw)
    other = right if kind == "ipd" else channels(mono)[0]
    acc = 0j
    for f in frames:
        sl, so = spectrum(left, f), spectrum(other, f)
        acc += sum(sl[i] * so[i].conjugate() for i in bins(subbands))
    return cmath.phase(acc) / (math.pi / 4)


def header(iid=None, icc=None, ext=0, cls=0, envelopes=1):
    """A parametric stereo header (flag set), then the frame class and envelope count field:
    `iid` and `icc` the modes (None: off), `envelopes` the 2-bit field."""
    s = "1" + ("0" if iid is None else "1" + format(iid, "03b"))
    s += "0" if icc is None else "1" + format(icc, "03b")
    return s + str(ext) + str(cls) + format(envelopes, "02b")


def extension(body, pad="0"):
    """The parametric stereo extension: its byte count, then `body` padded with `pad`."""
    body += pad * (-len(body) % 8)
    n = len(body) // 8
    return (format(n, "04b") if n < 15 else "1111" + format(n - 15, "08b")) + body


def load_books(path):
    """Code books from a generated Rust file: name -> {value: codeword}."""
    with open(path) as f:
        text = f.read()
    out = {}
    for name, body in re.findall(r"static (\w+): \[\(u32, u8, i8\); \d+\] = \[(.*?)\];", text, re.S):
        out[name] = {int(v): format(int(c, 2), "0%db" % int(n))
                     for c, n, v in re.findall(r"\(0b([01]+), (\d+), (-?\d+)\)", body)}
    return out
