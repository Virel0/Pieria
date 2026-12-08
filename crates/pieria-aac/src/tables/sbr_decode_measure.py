"""Makes the test streams of SBR's decoder and ffmpeg's output for them, and checks what ffmpeg
refuses once a frame's values are decoded: levels, noise floors and balances out of range,
pointers past the envelopes, and borders that don't rise.

    python3 sbr_decode_measure.py

Writes crates/pieria-aac/tests/files/sbr-decode-{mono,pair,coupled,ranges}.aac and ffmpeg's output for
each (-ffmpeg.f32: the stream's channels one after the other, each the full length). The
decoder's tests decode the streams whole and compare every sample.

The rules the decoder follows were found by decoding crafted frames with candidate rules and
comparing with ffmpeg's output sample by sample (docs/observations/aac-sbr-decode.md); the
streams here cover them. SBR is defined only by the paid ISO/IEC 14496-3, so nothing here
comes from it or from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard
library only; it takes a few seconds.
"""

import array
import os
import random
import re
import subprocess
import sys
import tempfile

import sbr_freq_measure as fq
import sbr_patch_measure as pm
import sbr_probe as sp
from probe import Bits, adts, ics_long, section
from syntax import BANDS

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = os.path.join(HERE, "..", "..", "tests", "files")
RATE = 6  # a 24000 Hz core
SEED = 3000
TMP = tempfile.mkdtemp()


def say(*parts):
    print(*parts, flush=True)


def load_books():
    """Every code book, from the generated tables: value -> codeword."""
    text = ""
    for name in ("sbr_books.rs", "sbr_noise_balance.rs"):
        with open(os.path.join(HERE, name)) as f:
            text += f.read()
    books = {}
    for name, body in re.findall(r"static (\w+): \[\(u32, u8, i8\)[^=]*= \[(.*?)\];", text, re.S):
        books[name] = {int(v): format(int(c, 2), "0%db" % int(n))
                       for c, n, v in re.findall(r"\(0b([01]+), (\d+), (-?\d+)\)", body)}
    return books


BOOKS = load_books()


class Header:
    """A header's fields and the tables it sets up at the core rate."""

    def __init__(self, start=8, stop=8, xover=0, fs=2, alter=1, nb=1, lb=2, lg=2, interp=1,
                 smooth=0, amp=1):
        self.amp = amp
        whole, high = pm.high_table(RATE, start, stop, xover, fs, alter)
        self.high, self.low = high, fq.halve(high)
        self.noise = fq.noise_edges(self.low, high[0], high[-1], [0.25, 1.0, 2.0, 3.0][nb])
        self.nh, self.nl, self.nq = len(self.high) - 1, len(self.low) - 1, len(self.noise) - 1
        self.bits = sp.header(amp=amp, start=start, stop=stop, xover=xover,
                              extra1=(fs, alter, nb), extra2=(lb, lg, interp, smooth))


def coded(values, time, kind, raw):
    """Values across time (steps) or across frequency (a raw first value, then steps)."""
    if time:
        return "".join(BOOKS[kind + "TIME"][v] for v in values)
    first = format(values[0], "0%db" % raw)
    return first + "".join(BOOKS[kind + "FREQUENCY"][b - a] for a, b in zip(values, values[1:]))


def grid(cls, n=1, res=None, vb0=0, vb1=0, s0=(), s1=(), ptr=0):
    """A time grid's bits: class 0 of n = 1, 2 or 4 envelopes, or classes 1 to 3 with their
    border fields, steps from the start (s0) and from the end (s1), and pointer."""
    res = res if res is not None else [1] * n
    if cls == 0:
        return "00" + format(n.bit_length() - 1, "02b") + str(res[0])
    n = len(s0) + len(s1) + 1
    p = format(ptr, "0%db" % n.bit_length())
    steps = "".join(format(f, "02b") for f in list(s0) + list(s1))
    if cls == 1:
        return "01" + format(vb1, "02b") + format(len(s1), "02b") + steps + p + "".join(
            str(r) for r in reversed(res))
    if cls == 2:
        return "10" + format(vb0, "02b") + format(len(s0), "02b") + steps + p + "".join(
            str(r) for r in res)
    return ("11" + format(vb0, "02b") + format(vb1, "02b") + format(len(s0), "02b")
            + format(len(s1), "02b") + steps + p + "".join(str(r) for r in res))


def envelopes_of(g):
    cls = int(g[:2], 2)
    if cls == 0:
        return 1 << int(g[2:4], 2)
    if cls in (1, 2):
        return int(g[4:6], 2) + 1
    return int(g[6:8], 2) + int(g[8:10], 2) + 1


def channel(h, g, envs, noises, edt=None, ndt=None, sines=None):
    """One channel's fields: envelope values per envelope (steps when coded across time),
    noise floors per noise envelope, and sinusoid flags (None: none sent)."""
    n = envelopes_of(g)
    amp = 0 if (g.startswith("00") and n == 1) else h.amp
    edt = edt or [0] * n
    ndt = ndt or [0] * len(noises)
    kind = "ENVELOPE_3_" if amp else "ENVELOPE_1_5_"
    return dict(grid=g, n=n, amp=amp, invf="00" * h.nq,
                dt="".join(map(str, edt)) + "".join(map(str, ndt)),
                env="".join(coded(v, t, kind, 6 if amp else 7) for v, t in zip(envs, edt)),
                noise="".join(coded(v, t, "NOISE_", 5) for v, t in zip(noises, ndt)),
                harm=None if sines is None else "".join(map(str, sines)))


def flags(c):
    return ("1" + c["harm"]) if c["harm"] is not None else "0"


def mono(c, hdr=None):
    return ((hdr or "0") + "0" + c["grid"] + c["dt"] + c["invf"] + c["env"] + c["noise"]
            + flags(c) + "0")


def pair(c0, c1, hdr=None):
    return ((hdr or "0") + "00" + c0["grid"] + c1["grid"] + c0["dt"] + c1["dt"] + c0["invf"]
            + c1["invf"] + c0["env"] + c1["env"] + c0["noise"] + c1["noise"] + flags(c0)
            + flags(c1) + "0")


def coupled(c0, balances, noise_balances, sines1=None, hdr=None, time=False):
    """A coupled pair: the first channel's fields, then the second's balances, coded across
    frequency, or as steps across time if `time`."""
    kind = "BALANCE_3_" if c0["amp"] else "BALANCE_1_5_"
    t = str(int(time))
    s = (hdr or "0") + "01" + c0["grid"] + c0["dt"] + t * (c0["n"] + len(noise_balances))
    s += c0["invf"] + c0["env"] + c0["noise"]
    s += "".join(coded(v, time, kind, 5 if c0["amp"] else 6) for v in balances)
    s += "".join(coded(v, time, "NOISE_BALANCE_" if time else "BALANCE_3_", 5)
                 for v in noise_balances)
    s += flags(c0) + (("1" + "".join(map(str, sines1))) if sines1 is not None else "0")
    return s + "0"


def core(seed, channels):
    """A core frame of 1024 lines of 1 or -1, signs drawn from `seed`; a pair's second channel
    draws its own."""
    edges = BANDS["LONG"][RATE]
    top = max(i for i, e in enumerate(edges) if e <= 1024)

    def one(rng, x):
        ics_long(x, 140, top)
        section(x, 1, top)
        for _ in range(top):
            x.raw(sp.SF_ZERO)
        x.raw("000")
        for _ in range(edges[top] // 4):
            x.raw(sp.BOOK1[tuple(rng.choice((-1, 1)) for _ in range(4))])

    x = Bits()
    if channels == 1:
        x.put(0, 3).put(0, 4)
        one(random.Random(seed), x)
    else:
        x.put(1, 3).put(0, 4).put(0, 1)
        one(random.Random(seed), x)
        one(random.Random(seed + 77777), x)
    return x


def stream(payloads, channels):
    out = []
    for i, p in enumerate(payloads):
        x = core(SEED + i, channels)
        if p is not None:
            sp.fill(x, p)
        x.put(7, 3)
        out.append(adts(x.bytes(), RATE, channels))
    return b"".join(out)


def ffmpeg(data):
    """ffmpeg's output as float lists per channel (it gives two for a mono SBR stream), and
    what it said."""
    path = os.path.join(TMP, "in.aac")
    with open(path, "wb") as f:
        f.write(data)
    p = subprocess.run([sp.FFMPEG, "-hide_banner", "-loglevel", "error", "-c:a", "aac", "-f",
                        "aac", "-i", path, "-f", "f32le", "-"], capture_output=True)
    a = array.array("f")
    a.frombytes(p.stdout[: len(p.stdout) // 4 * 4])
    said = [line.split("] ", 1)[-1] for line in p.stderr.decode().splitlines()]
    return [list(a[c::2]) for c in range(2)], said


def values(h, n, f, base=22):
    return [[base + (b + 3 * e + f) % 5 for b in range(h.nh)] for e in range(n)]


def mono_frames():
    """Frames covering each grid class, the pointer's cases, sinusoids, steps across time and
    resolution, header changes, a frame without SBR data and a refused one."""
    h = Header()
    lg0 = Header(lg=0, interp=0)
    amp0 = Header(lg=0, interp=0, amp=0)
    xo = Header(xover=1)
    sines = [1 if b in (3, 8) else 0 for b in range(h.nh)]
    later = [1 if b in (3, 10) else 0 for b in range(h.nh)]
    q = lambda n, a=8, b=12: [[a] * h.nq, [b] * h.nq][: 1 if n == 1 else 2]
    frames = []
    # 0: four envelopes loud enough at the stream's start for the gain cap, a sinusoid.
    frames.append(mono(channel(h, grid(0, 4), values(h, 4, 0, 27), q(4), sines=sines), h.bits))
    # 1: class 1 ending at 34, pointer at the last envelope, the first across time.
    g = grid(1, 3, vb1=1, s1=[1, 2], ptr=2)
    frames.append(mono(channel(h, g, [[0] * h.nh] + values(h, 3, 1)[1:], q(3), edt=[1, 0, 0],
                               sines=sines)))
    # 2: class 3 from 2 to 36, pointer at the next frame's first envelope, noise across time.
    g = grid(3, 4, res=[1, 0, 1, 1], vb0=1, vb1=2, s0=[0], s1=[1, 0], ptr=1)
    env = values(h, 4, 2)
    env[1] = env[1][: h.nl]
    frames.append(mono(channel(h, g, env, [[1] * h.nq, [12] * h.nq], ndt=[1, 0],
                               sines=later)))
    # 3: class 2 from 6, past the last frame's 36: a gap; pointer 1.
    frames.append(mono(channel(h, grid(2, 3, vb0=3, s0=[1, 0], ptr=1), values(h, 3, 3), q(3))))
    # 4: class 1 to 32, the pointer at the first envelope.
    frames.append(mono(channel(h, grid(1, 2, s1=[2], ptr=3), values(h, 2, 4), q(2, 4, 14),
                               sines=later)))
    # 5: class 2 from 2, the pointer past the last envelope.
    frames.append(mono(channel(h, grid(2, 4, vb0=1, s0=[1, 0, 1], ptr=5), values(h, 4, 5),
                               q(4))))
    # 6: a header changing only the gains' settings; the frame's first envelope a transient.
    frames.append(mono(channel(lg0, grid(0, 2), values(lg0, 2, 6), q(2), sines=sines),
                       lg0.bits))
    # 7: a header changing only the step size; steps across time from 3 dB values.
    g = grid(3, 2, vb1=3, s1=[2], ptr=0)
    frames.append(mono(channel(amp0, g, [[0] * amp0.nh, [1] * amp0.nh], q(2), edt=[1, 1]),
                       amp0.bits))
    # 8: no SBR data.
    frames.append(None)
    # 9: SBR back, with a crossover that moves the range's start.
    frames.append(mono(channel(xo, grid(1, 1, vb1=2, ptr=1), values(xo, 1, 9), [[6] * xo.nq]),
                       xo.bits))
    # 10: refused: a level below 0.
    bad = values(xo, 2, 10)
    bad[1] = [0] + [-1] * (xo.nh - 1)
    frames.append(mono(channel(xo, grid(3, 2, vb0=1, vb1=2, s0=[2]), bad, q(2))))
    # 11: the same header again brings SBR back.
    frames.append(mono(channel(xo, grid(0, 1), values(xo, 1, 11, 44), [[10] * xo.nq]),
                       xo.bits))
    # 12: a header moving the range's start up again, SBR on.
    xo2 = Header(xover=2)
    frames.append(mono(channel(xo2, grid(1, 2, vb1=2, s1=[1]), values(xo2, 2, 12), q(2)),
                       xo2.bits))
    return frames


def pair_frames():
    """A pair coded apart: each channel its own grid, pointer and sinusoids."""
    h = Header(lb=1, lg=1)
    left = [grid(1, 2, vb1=1, s1=[0], ptr=2), grid(3, 3, vb0=1, s0=[1], s1=[1], ptr=3),
            grid(0, 2), grid(2, 2, vb0=2, s0=[2], ptr=2)]
    right = [grid(0, 4), grid(2, 2, vb0=1, s0=[1], ptr=0), grid(1, 3, vb1=3, s1=[1, 1], ptr=1),
             grid(0, 1)]
    sines = [1 if b in (2, 9) else 0 for b in range(h.nh)]
    frames = []
    for f in range(3):
        cs = []
        for side, g in enumerate((left[f], right[f])):
            n = envelopes_of(g)
            cs.append(channel(h, g, values(h, n, f + 7 * side), [[6 + side * 4] * h.nq,
                                                                [11] * h.nq][: 1 if n == 1 else 2],
                              sines=sines if (f + side) % 2 else None))
        frames.append(pair(cs[0], cs[1], h.bits if f == 0 else None))
    return frames


def coupled_frames():
    """A coupled pair: balances in 3 dB steps, then a single envelope's in 1.5 dB steps."""
    h = Header(smooth=1)
    grids = [grid(3, 3, vb0=1, vb1=1, s0=[1], s1=[0], ptr=2), grid(0, 1),
             grid(1, 2, vb1=2, s1=[1], ptr=3)]
    frames = []
    for f, g in enumerate(grids):
        n = envelopes_of(g)
        centre = 12 if (g.startswith("00") and n == 1) else 6
        c0 = channel(h, g, values(h, n, f), [[5] * h.nq, [9] * h.nq][: 1 if n == 1 else 2],
                     sines=[1 if b == 5 else 0 for b in range(h.nh)])
        balances = [[centre + (b % 5) - 2 for b in range(h.nh)] for _ in range(n)]
        noise = [[3 + (b + f) % 7 for b in range(h.nq)] for _ in range(1 if n == 1 else 2)]
        frames.append(coupled(c0, balances, noise, sines1=[1 if b == 9 else 0
                                                           for b in range(h.nh)],
                              hdr=h.bits if f == 0 else None))
    return frames


def range_frames():
    """Ranges the copies don't fill to the end, and a range that narrows while frames reach
    past 32 and leave gaps."""
    short = Header(start=3, stop=1, nb=2)
    wide = Header(start=3, stop=4, nb=2)
    narrow = Header(start=3, stop=2, nb=2)
    q = lambda h: [[8] * h.nq, [12] * h.nq]
    return [
        mono(channel(short, grid(0, 2), values(short, 2, 0), q(short)), short.bits),
        mono(channel(short, grid(1, 2, vb1=3, s1=[1]), values(short, 2, 1), q(short))),
        mono(channel(short, grid(0, 1), values(short, 1, 2, 50), q(short)[:1])),
        mono(channel(short, grid(2, 2, vb0=2, s0=[1]), values(short, 2, 3), q(short))),
        mono(channel(wide, grid(3, 2, vb0=1, vb1=3, s0=[2]), values(wide, 2, 4), q(wide)),
             wide.bits),
        mono(channel(wide, grid(3, 2, vb0=3, vb1=2, s0=[1]), values(wide, 2, 3), q(wide))),
        mono(channel(narrow, grid(2, 2, vb0=3, s0=[1]), values(narrow, 2, 4), q(narrow)),
             narrow.bits),
        mono(channel(narrow, grid(2, 2, vb0=2, s0=[2]), values(narrow, 2, 5), q(narrow))),
        mono(channel(narrow, grid(0, 2), values(narrow, 2, 6), q(narrow))),
    ]


def levels(h, res, f, base=22):
    """Envelope values for envelopes of resolutions `res` (1 high, 0 low)."""
    return [[base + (b + 3 * e + f) % 5 + f % 7 for b in range(h.nh if r else h.nl)]
            for e, r in enumerate(res)]


def transition_frames():
    """Header changes, frames without SBR data and refused frames, one after another, each
    where a rule of "From frame to frame" shows (see aac-sbr-decode.md)."""
    on = Header(smooth=0, nb=2)
    off = Header(smooth=1, nb=2)
    up_off = Header(smooth=1, nb=2, xover=1)
    up_on = Header(smooth=0, nb=2, xover=1)
    down = Header(smooth=0, nb=2, start=7)
    one = Header(smooth=0, nb=0)
    q = lambda h, n=2: [[6 + 4 * k + 3 * i for i in range(h.nq)] for k in range(n)]
    sines = lambda h, k: [int((b + k) % 3 == 0) for b in range(h.nh)]
    def frame(h, g, res, f, hdr=False, n=2, edt=None, ndt=None, **kw):
        envs = levels(h, res, f)
        noise = q(h, n)
        # Steps across time of -1, 0 or 1 where asked.
        for e, t in enumerate(edt or []):
            envs[e] = [(b % 3) - 1 for b in range(len(envs[e]))] if t else envs[e]
        for k, t in enumerate(ndt or []):
            noise[k] = [(i % 3) - 1 for i in range(h.nq)] if t else noise[k]
        return mono(channel(h, g, envs, noise, edt=edt, ndt=ndt, **kw), h.bits if hdr else None)
    bad = mono(channel(on, grid(0, 2), [[0] + [-1] * (on.nh - 1)] * 2, q(on)), on.bits)
    return [
        # A transient in the stream's first slots: nothing to make there, boost at its top.
        frame(on, grid(1, 4, vb1=3, s1=[1, 2, 2], ptr=5), [1] * 4, 0, True),
        # Smoothing turned off then on: the history stood still meanwhile.
        frame(off, grid(0, 2), [1, 1], 1, True),
        frame(on, grid(0, 2), [1, 1], 2, True),
        # A header moving the range while smoothing is off, then on again: the history kept,
        # by subband from the range's first.
        frame(up_off, grid(0, 2), [1, 1], 3, True),
        frame(up_on, grid(0, 2), [1, 1], 4, True),
        # Smoothing off over a frame reaching past 32: its last slots enter the history.
        frame(up_off, grid(3, 2, vb1=3, s0=[2]), [1, 1], 0, True),
        frame(up_off, grid(0, 2), [1, 1], 1),
        frame(up_on, grid(0, 2), [1, 1], 2, True, sines=sines(up_on, 0)),
        # Sinusoids kept across a header that moves the range, by the subband they sit in.
        frame(on, grid(1, 3, [1, 1, 0], vb1=1, s1=[1, 2], ptr=2), [1, 1, 0], 3, True,
              sines=sines(on, 0)),
        # Steps across time from each envelope's own row, after a header that moves the
        # range's start down; the slots the last frame reached keep its high band.
        frame(down, grid(3, 4, [0, 1, 0, 1], vb0=1, vb1=1, s0=[1], s1=[1, 2]), [0, 1, 0, 1], 4,
              True,
              edt=[1, 0, 0, 0]),
        # Noise floors stepped across time from their own rows when the noise bands change.
        frame(one, grid(0, 1), [1], 0, True, n=1),
        frame(on, grid(0, 2), [1, 1], 1, True, ndt=[1, 1]),
        # A frame reaching 38, then the range's start moving up: nothing to copy from below
        # it in the first six slots.
        frame(down, grid(3, 2, vb0=3, vb1=3, s0=[2]), [1, 1], 2, True),
        frame(on, grid(0, 2), [1, 1], 3, True),
        # Below a range's start the buffers keep what they held: a gap shows it.
        None,
        frame(up_on, grid(0, 2), [1, 1], 4, True),
        frame(on, grid(0, 2), [1, 1], 0, True),
        frame(on, grid(3, 2, vb0=2, vb1=1, s0=[2]), [1, 1], 1),
        # A refused frame while SBR is off still sets where the next frame counts from.
        None,
        bad,
        frame(on, grid(2, 2, vb0=3, s0=[1]), [1, 1], 2, True),
        # A frame refused for a noise floor: its envelopes' values stay for the next steps.
        mono(channel(on, grid(0, 2), [levels(on, [1], 3)[0], [3] * on.nh],
                     [[29] * on.nq, [2] * on.nq], edt=[0, 1], ndt=[0, 1])),
        frame(on, grid(0, 2), [1, 1], 4, True, edt=[1, 1], ndt=[1, 1]),
    ]


def refusal_frames():
    """Frames refused for a value out of range, each followed by frames whose steps across
    time read what it left: the resolution of its grid's last envelope, the rows written up
    to the value refused, that value itself, and noise floors the same way."""
    rng = random.Random(5)
    lo, hi = Header(), Header(start=7)
    short, wide_noise, narrow_noise = Header(stop=4), Header(nb=3), Header(nb=2)
    rows = lambda h, n, res=1: [[rng.randint(20, 30) for _ in range(h.nh if res else h.nl)]
                                for _ in range(n)]
    floors = lambda h, n: [[rng.randint(8, 14) for _ in range(h.nq)] for _ in range(n)]
    steps = lambda n: [rng.randint(-1, 1) for _ in range(n)]
    h = lo
    out = [
        # The resolution: a refused frame of a low and a high envelope, then a high one
        # stepping across time.
        mono(channel(h, grid(0, 2, [0, 0]), rows(h, 2, 0), floors(h, 2)), h.bits),
        mono(channel(h, grid(1, 2, [0, 1], s1=[1]), [[0] + [-1] * (h.nl - 1), rows(h, 1)[0]],
                     floors(h, 2))),
        mono(channel(h, grid(0, 1, [1]), [steps(h.nh)], [[1] * h.nq], edt=[1], ndt=[1]),
             h.bits),
        # The rows: a refused frame's first envelope stays in its row, which a low envelope
        # copies on for the next frame, whose wider range steps from it.
        mono(channel(h, grid(0, 2), [[rng.randint(35, 45) for _ in range(h.nh)],
                                     [0, -1] + [-1] * (h.nh - 2)], floors(h, 2))),
        mono(channel(h, grid(0, 1, [0]), rows(h, 1, 0), floors(h, 1)), h.bits),
        mono(channel(hi, grid(0, 1, [0]), [steps(hi.nl)], [[1] * hi.nq], edt=[1], ndt=[1]),
             hi.bits),
        mono(channel(hi, grid(0, 2, [0, 0]), rows(hi, 2, 0), floors(hi, 2))),
    ]
    # The value refused: it stays in its row, and the step from it is refused in turn.
    h = lo
    out += [
        mono(channel(h, grid(0, 2), rows(h, 2), floors(h, 2)), h.bits),
        mono(channel(h, grid(0, 2), [rows(h, 1)[0], [30] + [0] * (h.nh - 2) + [-31]],
                     floors(h, 2))),
        mono(channel(short, grid(0, 2), rows(short, 2), floors(short, 2)), short.bits),
        mono(channel(h, grid(0, 1), [[0] * (h.nh - 1) + [1]], [[1] * h.nq], edt=[1], ndt=[1]),
             h.bits),
    ]
    # Noise floors: a refused frame's first noise envelope stays in its row.
    w, n = wide_noise, narrow_noise
    out += [
        mono(channel(w, grid(0, 2), rows(w, 2), floors(w, 2)), w.bits),
        mono(channel(w, grid(0, 2), rows(w, 2), [[10] * w.nq, [12] + [0] * (w.nq - 2) + [-13]])),
        mono(channel(n, grid(0, 2), rows(n, 2), floors(n, 2)), n.bits),
        mono(channel(w, grid(0, 1), rows(w, 1), [[0] * (w.nq - 1) + [1]], ndt=[1]), w.bits),
        mono(channel(w, grid(0, 2), rows(w, 2), floors(w, 2))),
    ]
    return out


def refusal_pair_frames():
    """A coupled pair refused for its first channel's noise floor: ffmpeg reads the pair
    channel by channel, so the second's balances weren't read and the next steps start from
    the frame before."""
    rng = random.Random(6)
    h = Header(nb=2)
    rows = lambda n: [[rng.randint(20, 30) for _ in range(h.nh)] for _ in range(n)]
    floors = lambda n: [[rng.randint(8, 14) for _ in range(h.nq)] for _ in range(n)]
    balances = lambda n, k: [[rng.randint(4, 8) for _ in range(k)] for _ in range(n)]
    out = []
    for f in range(4):
        noise = floors(2)
        if f == 1:
            noise[1] = [10] + [-1] * (h.nq - 1)
        if f == 2:
            c = channel(h, grid(0, 1), rows(1), floors(1))
            out.append(coupled(c, [[rng.randint(-1, 1) for _ in range(h.nh)]], [[1] * h.nq],
                               hdr=h.bits, time=True))
            continue
        c = channel(h, grid(0, 2), rows(2), noise)
        out.append(coupled(c, balances(2, h.nh), balances(2, h.nq),
                           hdr=h.bits if f == 0 else None))
    return out


def overflow_frames(pair):
    """An envelope whose level overflows, in a single channel or a coupled pair, between
    ordinary frames: ffmpeg gives the band the energy floor."""
    h = Header(nb=1, smooth=1, amp=0)
    out = []
    for f in range(4):
        envs = [[30] * h.nh, [120 if f == 2 else 30] * h.nh]
        c = channel(h, grid(0, 2), envs, [[10] * h.nq] * 2)
        hdr = h.bits if f == 0 else None
        if pair:
            out.append(coupled(c, [[18] * h.nh] * 2, [[6] * h.nq] * 2, hdr=hdr))
        else:
            envs[1] = [125 if f == 2 else 30] * h.nh
            out.append(mono(channel(h, grid(0, 2), envs, [[10] * h.nq] * 2), hdr))
    return out


def write(name, payloads, channels, expected):
    data = stream(payloads, channels)
    out, said = ffmpeg(data)
    if len(out[0]) != 2048 * len(payloads):
        sys.exit("%s: ffmpeg gave %d samples" % (name, len(out[0])))
    if said != expected:
        sys.exit("%s: ffmpeg said %r" % (name, said))
    with open(os.path.join(FILES, "sbr-decode-%s.aac" % name), "wb") as f:
        f.write(data)
    samples = array.array("f", [v for ch in out[:channels] for v in ch])
    with open(os.path.join(FILES, "sbr-decode-%s-ffmpeg.f32" % name), "wb") as f:
        f.write(samples.tobytes())
    peak = max(abs(v) for v in samples)
    say("%s: %d frames, %d channel(s), peak %.3g, ffmpeg said %r" % (
        name, len(payloads), channels, peak, said))


def limits():
    """What ffmpeg says for values out of range after steps across time, and for pointers."""
    for amp, raw, steps in ((0, 120, (7, 8)), (1, 60, (3, 4))):
        h = Header(amp=amp)
        start = mono(channel(h, grid(0, 2), [[raw] * h.nh] * 2, [[28] * h.nq] * 2), h.bits)
        for step in steps:
            nxt = mono(channel(h, grid(0, 2), [[step] * h.nh, [0] * h.nh], [[28] * h.nq] * 2,
                               edt=[1, 1]))
            said = ffmpeg(stream([start, nxt], 1))[1]
            say("%s dB steps: level %d: %r" % ("3" if amp else "1.5", raw + step, said[:1]))
    h = Header()
    start = mono(channel(h, grid(0, 2), [[63] * h.nh] * 2, [[28] * h.nq] * 2), h.bits)
    up = lambda step: mono(channel(h, grid(0, 2), [[step] * h.nh, [0] * h.nh],
                                   [[28] * h.nq] * 2, edt=[1, 1]))
    for last in (4, 5):
        said = ffmpeg(stream([start] + [up(12)] * 5 + [up(last)], 1))[1]
        say("3 dB steps: level %d: %r" % (123 + last, [m for m in said if "invalid" in m][:1]))
    start = mono(channel(h, grid(0, 2), [[20] * h.nh] * 2, [[28] * h.nq] * 2), h.bits)
    for step in (2, 3, -29):
        nxt = mono(channel(h, grid(0, 2), [[20] * h.nh] * 2, [[step] * h.nq, [0] * h.nq],
                           ndt=[1, 1]))
        say("noise floor %d: %r" % (28 + step, ffmpeg(stream([start, nxt], 1))[1][:1]))
    h = Header()
    for n, cls in ((4, 1), (4, 2), (5, 3)):
        for ptr in (n + 1, n + 2):
            if cls == 1:
                g = grid(1, n, vb1=1, s1=[0] * (n - 1), ptr=ptr)
            elif cls == 2:
                g = grid(2, n, s0=[0] * (n - 1), ptr=ptr)
            else:
                g = grid(3, n, vb0=1, vb1=1, s0=[0, 0], s1=[0, 0], ptr=ptr)
            frame = mono(channel(h, g, values(h, n, 0), [[10] * h.nq] * 2), h.bits)
            say("class %d, %d envelopes, pointer %d: %r" % (cls, n, ptr,
                                                              ffmpeg(stream([frame], 1))[1]))


def main():
    limits()
    write("mono", mono_frames(), 1, ["No quantized data read for sbr_dequant.",
                                     "env_facs_q 255 is invalid"])
    write("pair", pair_frames(), 2, [])
    write("coupled", coupled_frames(), 2, [])
    write("ranges", range_frames(), 1, [])
    write("transitions", transition_frames(), 1, ["No quantized data read for sbr_dequant.",
                                                  "    Last message repeated 1 times",
                                                  "env_facs_q 255 is invalid",
                                                  "noise_facs_q 31 is invalid"])
    write("refusals", refusal_frames(), 1, ["env_facs_q 255 is invalid",
                                            "    Last message repeated 2 times",
                                            "env_facs_q 225 is invalid",
                                            "env_facs_q 226 is invalid",
                                            "noise_facs_q 243 is invalid",
                                            "noise_facs_q 244 is invalid"])
    write("refusals-pair", refusal_pair_frames(), 2, ["noise_facs_q 255 is invalid"])
    overflow = ["envelope scalefactor overflow in dequant", "    Last message repeated 11 times"]
    write("overflow", overflow_frames(False), 1, overflow)
    write("overflow-pair", overflow_frames(True), 2, overflow)


if __name__ == "__main__":
    main()
