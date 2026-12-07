"""Checks the parts of SBR's layout that docs/observations/aac-sbr-syntax.md records, with
crafted frames decoded by two black-box decoders, ffmpeg's (`aac`) and Apple's AudioToolbox
(through `afconvert`), and measures the code book a coupled pair's noise floor balances use
across time. Writes sbr_noise_balance.rs. Also checks what ffmpeg refuses: raw noise floors,
headers of too many noise bands or copies, and what it decodes after a refused frame.

    python3 sbr_layout_measure.py

Each check compares whole outputs: two streams that differ only in how they code the same
thing decode to the same samples, bit for bit, in each decoder, when the layout is read as
recorded. SBR is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or
from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only; it
takes about a minute and a half.
"""

import array
import hashlib
import os
import random
import re
import subprocess
import sys

import sbr_adjust as A
import sbr_floor as F
import sbr_probe as sp

HERE = os.path.dirname(os.path.abspath(__file__))
FRAMES = 5
SEED = 3000


def say(*parts):
    print(*parts, flush=True)


def load_books():
    text = open(os.path.join(HERE, "sbr_books.rs")).read()
    out = {}
    for name, body in re.findall(r"static (\w+): \[\(u32, u8, i8\); \d+\] = \[(.*?)\];", text, re.S):
        out[name] = {int(v): format(int(c, 2), "0%db" % int(n))
                     for c, n, v in re.findall(r"\(0b([01]+), (\d+), (-?\d+)\)", body)}
    return out


BOOKS = load_books()


def code(book, value):
    return BOOKS[book][value]


def coded(values, raw, book):
    """Values across frequency: the first in `raw` bits, then each step with `book`."""
    return format(values[0], "0%db" % raw) + "".join(
        code(book, b - a) for a, b in zip(values, values[1:]))


def stream(h, payloads, pair=False, ext=13):
    """ADTS frames of the core lines (a pair of them with `pair`), each with its payload."""
    out = []
    for i, p in enumerate(payloads):
        x = sp.pair(SEED + i, rate_index=h.rate, top=1024) if pair else sp.core(
            SEED + i, rate_index=h.rate, top=1024)
        if p is not None:
            sp.fill(x, p, ext)
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), h.rate, 2 if pair else 1))
    return b"".join(out)


def output(data, decoder):
    """A digest of a decoder's whole output and its length in samples, or None."""
    ch = sp.decode(data, decoder)
    if not ch:
        return None
    raw = array.array("f", [v for c in ch for v in c]).tobytes()
    return len(ch[0]), hashlib.sha256(raw).hexdigest()[:16]


def outputs(data):
    return tuple(output(data, d) for d in sp.DECODERS)


def complaint(data):
    """ffmpeg's first complaint about the stream, if any."""
    path = os.path.join(sp._TMP, "complaint.aac")
    with open(path, "wb") as f:
        f.write(data)
    p = subprocess.run([sp.FFMPEG, "-hide_banner", "-c:a", "aac", "-f", "aac", "-i", path,
                        "-f", "null", "-"], capture_output=True, text=True)
    lines = [ln.split("] ", 1)[-1] for ln in p.stderr.splitlines() if "[aac @" in ln]
    return lines[0] if lines else ""


def frames(h, data):
    """The data in every frame, the first with the header."""
    return [h.bits + data(f) for f in range(1)] + ["0" + data(f) for f in range(1, FRAMES)]


class Mono:
    """A single channel's data: two envelopes of high resolution in 3 dB steps, noise floors,
    inverse filtering and sinusoids that differ from band to band."""

    def __init__(self, h):
        self.h = h
        self.nh, self.nq = len(h.high) - 1, len(h.noise) - 1

    def parts(self, f):
        nh, nq = self.nh, self.nq
        env = "".join(A.envelope_bits([8 + (3 * b + 5 * e + 7 * f) % 9 for b in range(nh)], 1)
                      for e in range(2))
        noise = "".join(coded([4 + (2 * b + 5 * e + 3 * f) % 11 for b in range(nq)], 5,
                              "NOISE_FREQUENCY") for e in range(2))
        harm = "1" + "".join("1" if (b + f) % 5 == 0 else "0" for b in range(nh))
        return sp.fixfix(2, 1), "0000", "".join(format((b + f) % 4, "02b") for b in range(nq)), \
            env, noise, harm

    def data(self, f, lead="0"):
        return lead + "".join(self.parts(f)) + "0"


class Other:
    """A second channel's data unlike Mono's: one envelope of low resolution."""

    def __init__(self, h):
        self.h = h
        self.nl, self.nh, self.nq = len(h.low) - 1, len(h.high) - 1, len(h.noise) - 1

    def parts(self, f):
        env = A.envelope_bits([40 - 2 * (f % 3)] + [36 + b % 3 for b in range(1, self.nl)], 0)
        noise = coded([10 + b for b in range(self.nq)], 5, "NOISE_FREQUENCY")
        return (sp.fixfix(1, 0), "00", "10" * self.nq, env, noise,
                "1" + "0" * 5 + "1" + "0" * (self.nh - 6))

    def data(self, f, lead="0"):
        return lead + "".join(self.parts(f)) + "0"


def reserved_bits():
    """How many bits follow a set first bit: in a single channel's data and in a pair's."""
    h = F.Setup(nb=2)
    m, o = Mono(h), Other(h)
    want = outputs(stream(h, frames(h, m.data)))
    found = [k for k in range(10) if all(
        outputs(stream(h, frames(h, lambda f: m.data(f, "1" + fill * k)))) == want
        for fill in "01")]
    say("bits after a set first bit, single channel:", found)

    def pair(f, lead, order):
        a, b = m.parts(f), o.parts(f)
        if order == "field by field":
            body = "".join(x + y for x, y in zip(a, b))
        elif order == "envelopes and noise floors a channel at a time":
            body = "".join(a[:3][i] + b[:3][i] for i in range(3)) + a[3] + a[4] + b[3] + b[4] \
                + a[5] + b[5]
        else:
            body = "".join(a) + "".join(b)
        return lead + "0" + body + "0"

    left = [output(stream(h, frames(h, m.data)), d) for d in sp.DECODERS]
    right = [output(stream(h, frames(h, o.data)), d) for d in sp.DECODERS]
    for order in ("field by field", "envelopes and noise floors a channel at a time",
                  "a channel at a time"):
        for lead in ["0"] + ["1" + fill * 8 for fill in "01"]:
            got = []
            for i, d in enumerate(sp.DECODERS):
                ch = sp.decode(stream(h, frames(h, lambda f: pair(f, lead, order)), pair=True), d)
                halves = [] if not ch else [
                    (len(c), hashlib.sha256(array.array("f", list(c) * 2).tobytes())
                     .hexdigest()[:16]) for c in ch]
                got.append(halves == [left[i], right[i]] if halves else False)
            say("pair, %s, first bits %s: both channels as mono:" % (order, lead[:2]), got)
    found = [k for k in range(4, 12) if all(
        outputs(stream(h, frames(h, lambda f: pair(f, "1" + fill * k, "field by field")),
                       pair=True))
        == outputs(stream(h, frames(h, lambda f: pair(f, "0", "field by field")), pair=True))
        for fill in "01")]
    say("bits after a set first bit, pair:", found)


def defaults():
    """The fields a header without its extra fields takes, and whether a later header without
    them goes back to those or keeps the last ones."""
    plain = F.Setup(nb=2)
    m = Mono(plain)
    for which in ("first", "second"):
        without = sp.header(amp=1, start=8, stop=8,
                            extra1=None if which == "first" else (2, 1, 2),
                            extra2=None if which == "second" else (2, 0, 1, 1))
        base = F.Setup(nb=2, lb=2, lg=0)
        want = outputs(stream(base, [without + m.data(0)] + [
            "0" + m.data(f) for f in range(1, FRAMES)]))
        found = []
        if which == "first":
            for fs in range(4):
                for alter in range(2):
                    for nb in range(4):
                        try:
                            h = F.Setup(fs=fs, alter=alter, nb=nb, lb=2, lg=0)
                        except ValueError:
                            continue
                        if outputs(stream(h, frames(h, Mono(h).data))) == want:
                            found.append((fs, alter, nb))
        else:
            for lb in range(4):
                for lg in range(4):
                    for interp in range(2):
                        for smooth in range(2):
                            h = F.Setup(nb=2, lb=lb, lg=lg, interp=interp, smooth=smooth)
                            if outputs(stream(h, frames(h, m.data))) == want:
                                found.append((lb, lg, interp, smooth))
        say("header without its %s extra fields decodes as:" % which, found)
    a = F.Setup(fs=1, alter=0, nb=1, lb=0, lg=3, interp=0, smooth=0)
    d = F.Setup(nb=2, lb=2, lg=2, interp=1, smooth=1)
    bare = sp.header(amp=1, start=8, stop=8)
    got = []
    for later, h in ((bare, d), (d.bits, d), (a.bits, a)):
        data = [a.bits + Mono(a).data(0)] + ["0" + Mono(a).data(f) for f in (1, 2)]
        data += [later + Mono(h).data(3)] + ["0" + Mono(h).data(f) for f in (4, 5)]
        got.append(outputs(stream(a, data)))
    say("a later header without extra fields decodes as one with the defaults:",
        got[0] == got[1], "; as one keeping the last ones:", got[0] == got[2])


def grid(cls, n, res):
    """A grid of class `cls` and n envelopes, its 2-bit fields 0, the pointer 0."""
    if cls == 0:
        return "00" + format(n.bit_length() - 1, "02b") + res[0]
    rel = "00" * (n - 1)
    head = format(cls, "02b") + ("00" + format(n - 1, "02b") if cls < 3 else
                                 "0000" + format(n - 1 - (n - 1) // 2, "02b")
                                 + format((n - 1) // 2, "02b"))
    sent = res[::-1] if cls == 1 else res
    return head + rel + "0" * n.bit_length() + "".join(sent)


def envelopes():
    """How many envelopes ffmpeg takes, and the step size of a frame's only envelope."""
    h = F.Setup(nb=2)
    nh, nl, nq = len(h.high) - 1, len(h.low) - 1, len(h.noise) - 1

    def data(cls, n, amp, header):
        def one(f):
            env = "".join(A.envelope_bits([20 * (2 - amp)] * nh, amp) for _ in range(n))
            nn = 1 if n == 1 else 2
            return ("0" + grid(cls, n, "1" * n) + "0" * (n + nn) + "00" * nq + env
                    + coded([20] * nq, 5, "NOISE_FREQUENCY") * nn + "00")
        return [header + one(0)] + ["0" + one(f) for f in range(1, FRAMES)]

    for cls, n in ((0, 4), (0, 8), (3, 5), (3, 6), (3, 7)):
        s = stream(h, data(cls, n, 1, h.bits))
        say("class %d, %d envelopes: ffmpeg says %r" % (cls, n, complaint(s)))
    for cls in range(4):
        same = {}
        for header_amp in (0, 1):
            hdr = sp.header(amp=header_amp, start=8, stop=8, extra1=(2, 1, 2),
                            extra2=(0, 3, 1, 1))
            for amp in (0, 1):
                same[(header_amp, amp)] = outputs(stream(h, data(cls, 1, amp, hdr)))
        say("class %d, one envelope under a 3 dB header reads in %s dB steps" % (
            cls, "1.5" if same[(1, 0)] == same[(0, 0)] else
            "3" if same[(1, 1)] == same[(0, 0)] else "neither"))


def extensions():
    """Extension type 14's check bits, and extended data."""
    h = F.Setup(nb=2)
    m = Mono(h)
    want = outputs(stream(h, frames(h, m.data)))
    rng = random.Random(1)
    for k in (0, 8, 9, 10, 11, 12):
        checks = [0] + [rng.randrange(1 << k) for _ in range(3)] if k else [0]
        got = [outputs(stream(h, [(format(c, "0%db" % k) if k else "") + p
                                  for p in frames(h, m.data)], ext=14)) for c in checks]
        say("type 14, %d check bits: ffmpeg as type 13: %s; AudioToolbox output: %s" % (
            k, all(g[0] == want[0] for g in got), got[0][1] is not None))
    bare = outputs(stream(h, [None] * FRAMES))
    for n in (1, 7, 14, 15, 35):
        count = format(n, "04b") if n < 15 else "1111" + format(n - 15, "08b")
        ext = count + "0" * 8 * n
        data = [p[:-1] + "1" + ext for p in frames(h, m.data)]
        got = outputs(stream(h, data))
        say("extended data of %d bytes: ffmpeg as without: %s; AudioToolbox as without: %s, "
            "as the core alone: %s" % (n, got[0] == want[0], got[1] == want[1],
                                       got[1] == bare[1]))


class Coupled:
    """A coupled pair's data at four noise bands: one envelope or two (high resolution), the
    first channel's noise floors at 12, sinusoids in a band of each channel; the second
    channel's balances even, its noise floor balances given."""

    def __init__(self, h, n=1, three_db=True):
        self.h, self.n = h, n
        self.nh, self.nq = len(h.high) - 1, len(h.noise) - 1
        self.amp = 1 if three_db and n > 1 else 0

    def data(self, noise, flags):
        nh, nq, n = self.nh, self.nq, self.n
        level = 15 if self.amp else 30
        env = "".join(A.envelope_bits([level] * nh, self.amp) if e == 0 else
                      code("ENVELOPE_%s_TIME" % ("3" if self.amp else "1_5"), 0) * nh
                      for e in range(n))
        bal_book = "BALANCE_%s_" % ("3" if self.amp else "1_5")
        bal = "".join(coded([6 if self.amp else 12] * nh, 5 if self.amp else 6,
                            bal_book + "FREQUENCY") if e == 0 else
                      code(bal_book + "TIME", 0) * nh for e in range(n))
        floors = "".join(coded([12] * nq, 5, "NOISE_FREQUENCY") if e == 0 else
                         code("NOISE_TIME", 0) * nq for e in range(min(n, 2)))
        harm = "".join("1" + "".join("1" if b == band else "0" for b in range(nh))
                       for band in (7, 3))
        return "0" + "1" + sp.fixfix(n, 1) + flags + "00" * nq + env + floors + bal + noise \
            + harm + "0"


def noise_balances():
    """The books a coupled pair's noise floor balances use: across frequency, then the one
    across time, searched codeword by codeword."""
    h = F.Setup(nb=3)
    c = Coupled(h)
    nq = c.nq
    across = "0" * (c.n + 1)
    say("noise floor balances, raw values ffmpeg takes:", [
        v for v in range(32) if not complaint(stream(h, [h.bits + c.data(
            format(v, "05b") + "0" * (nq - 1), across + across)] * FRAMES, pair=True))])

    found = search(h, c)
    by_word = {v: k for k, v in found.items()}
    for book in ("BALANCE_3_FREQUENCY", "BALANCE_1_5_FREQUENCY", "NOISE_FREQUENCY"):
        same = 0
        for steps in ([5, -6, 0], [6, -6, 5], [-4, 3, 2]):
            values = [6]
            for st in steps:
                values.append(values[-1] + st)
            by_freq = format(6, "05b") + "".join(code(book, st) for st in steps)
            by_time = "".join(by_word[v - 6] for v in values)
            a = outputs(balance_stream(h, c, 6, by_freq, False))
            b = outputs(balance_stream(h, c, 6, by_time, True))
            same += a == b and None not in a
        say("across frequency with %s: frames decoding as across time: %d of 3" % (book, same))
    return found


def balance_stream(h, c, base, first, time):
    """Frames whose second frame's noise floor balances are `first`, across time from `base`
    in every band when `time`, else across frequency."""
    flags = "00"
    still = c.data(format(base, "05b") + "0" * (c.nq - 1), flags + flags)
    probe = c.data(first, flags + ("01" if time else "00"))
    return stream(h, [h.bits + still, "0" + probe] + ["0" + still] * (FRAMES - 2), pair=True)


def search(h, c):
    """Searches the code tree across time: a prefix is a codeword when its frame decodes as
    the same balances coded across frequency, its band moved and the others not."""
    refs = {}

    def value(prefix, base):
        if base not in refs:
            refs[base] = {}
            for v in range(16):
                if abs(v - base) <= 12:
                    noise = format(v, "05b") + code("BALANCE_3_FREQUENCY", base - v) \
                        + "0" * (c.nq - 2)
                    refs[base][outputs(balance_stream(h, c, base, noise, False))] = v - base
        got = outputs(balance_stream(h, c, base, prefix + "0" * (c.nq - 1), True))
        return refs[base].get(got)

    found, todo = {}, ["0", "1"]
    while todo and sum(2.0 ** -len(k) for k in found) < 1:
        prefix = todo.pop(0)
        for base in (6, 12, 2):
            v = value(prefix, base)
            if v is not None:
                found[prefix] = v
                break
        else:
            if len(prefix) < 16:
                todo += [prefix + "0", prefix + "1"]
    say("noise floor balances across time: %d codewords, Kraft sum %s, values %d to %d" % (
        len(found), sum(2.0 ** -len(k) for k in found), min(found.values()),
        max(found.values())))
    return found


def found_zero(found):
    """The codeword of a step of 0 across time."""
    return next(k for k, v in found.items() if v == 0)


def check_two_envelopes(found):
    """The same codewords in the second of two noise envelopes, under each header step size:
    each frame decodes as its balances coded across frequency."""
    h = F.Setup(nb=3)
    for three_db in (False, True):
        c = Coupled(h, n=2, three_db=three_db)
        hdr = sp.header(amp=int(three_db), start=8, stop=8, extra1=(2, 1, 3), extra2=(2, 3, 1, 1))
        wrong = 0
        for word, v in found.items():
            base = 6 if -6 <= v <= 9 else (12 if v < 0 else 2)
            flat = format(base, "05b") + "0" * (c.nq - 1)
            zero = found_zero(found)
            still = c.data(flat + zero * c.nq, "0101" + "0101")
            by_time = c.data(word + "0" * (c.nq - 1) + zero * c.nq, "0101" + "0111")
            by_freq = c.data(format(base + v, "05b") + code("BALANCE_3_FREQUENCY", -v)
                             + "0" * (c.nq - 2) + zero * c.nq, "0101" + "0101")
            a = outputs(stream(h, [hdr + still, "0" + by_time] + ["0" + still] * 3, pair=True))
            b = outputs(stream(h, [hdr + still, "0" + by_freq] + ["0" + still] * 3, pair=True))
            wrong += a != b or None in a
        say("two envelopes, %s dB header: codewords decoding unlike their values: %d of %d" % (
            "3" if three_db else "1.5", wrong, len(found)))


def balance_steps():
    """A frame's only envelope codes its balances in 1.5 dB steps under either header."""
    h = F.Setup(nb=3)
    c = Coupled(h)
    nh = c.nh
    bal = format(12, "06b") + "".join(code("BALANCE_1_5_FREQUENCY", d)
                                      for d in [5, -7, 4, 6, -8] + [0] * (nh - 6))
    got = []
    for amp in (0, 1):
        hdr = sp.header(amp=amp, start=8, stop=8, extra1=(2, 1, 3), extra2=(2, 3, 1, 1))
        data = c.data(format(6, "05b") + "0" * (c.nq - 1), "0000")
        data = data.replace(coded([12] * nh, 6, "BALANCE_1_5_FREQUENCY"), bal, 1)
        got.append(outputs(stream(h, [hdr + data] + ["0" + data] * (FRAMES - 1), pair=True)))
    say("one envelope's balances, 1.5 dB books: the same under both headers:",
        got[0] == got[1] and None not in got[0])


def noise_floor_raw():
    """The raw noise floors ffmpeg takes in a single channel, every band the same."""
    h = F.Setup(nb=2)
    m = Mono(h)

    def data(v, f):
        grid, dirs, invf, env, _, harm = m.parts(f)
        flat = coded([v] * m.nq, 5, "NOISE_FREQUENCY")
        return "0" + grid + dirs + invf + env + flat + flat + harm + "0"

    say("noise floors, raw values ffmpeg takes:", [
        v for v in range(32) if not complaint(stream(h, frames(h, lambda f: data(v, f))))])


class Rate:
    """Just the core rate, which `stream` needs of a header."""

    def __init__(self, rate):
        self.rate = rate


def headers():
    """Every header the bands rules take, with its noise band count, and those whose copies
    ffmpeg refuses (aac-sbr-patches.md), at every core rate and frequency scale."""
    taken, copies = [], []
    for rate in range(13):
        for start in range(16):
            for stop in range(16):
                for xover in range(8):
                    for fs in range(4):
                        for alter in range(2):
                            t = A.pm.high_table(rate, start, stop, xover, fs, alter)
                            if t is None:
                                continue
                            whole, high = t
                            made = A.pm.patches(whole, high[0], A.GOAL[rate])
                            key = (rate, start, stop, xover, fs, alter)
                            if made is None or len(made) > 6:
                                copies.append(key)
                                continue
                            low = A.bands.halve(high)
                            for nb in range(4):
                                edges = A.bands.noise_edges(low, high[0], high[-1],
                                                            F.PER_OCTAVE[nb])
                                taken.append((key + (nb,), len(edges) - 1))
    return taken, copies


def header_refusal(key):
    """ffmpeg's complaints about frames of a header (and noise bands 2 unless given)."""
    rate, start, stop, xover, fs, alter = key[:6]
    nb = key[6] if len(key) > 6 else 2
    hdr = sp.header(amp=1, start=start, stop=stop, xover=xover, extra1=(fs, alter, nb))
    data = stream(Rate(rate), [hdr + "0" * 64] * 2)
    path = os.path.join(sp._TMP, "refusal.aac")
    with open(path, "wb") as f:
        f.write(data)
    p = subprocess.run([sp.FFMPEG, "-hide_banner", "-c:a", "aac", "-f", "aac", "-i", path,
                        "-f", "null", "-"], capture_output=True, text=True)
    return " ".join(ln for ln in p.stderr.splitlines() if "[aac @" in ln)


def header_limits():
    """ffmpeg refuses headers of more than five noise bands, and of more copies than it takes
    at every frequency scale."""
    taken, copies = headers()
    counts = {}
    for _, n in taken:
        counts[n] = counts.get(n, 0) + 1
    say("headers the bands rules take, by noise bands:", sorted(counts.items()))
    rng = random.Random(SEED)
    five = rng.sample([k for k, n in taken if n == 5], 400)
    many = [(k, n) for k, n in taken if n > 5]
    said = {}
    for k, n in [(k, 5) for k in five] + many:
        refused = "Too many noise floor scale factors" in header_refusal(k)
        said[(n, refused)] = said.get((n, refused), 0) + 1
    say("noise bands, refused by ffmpeg for them: (bands, refused): headers:", sorted(said.items()))
    why = {}
    for k in copies:
        text = header_refusal(k)
        reason = ("Too many patches" if "Too many patches" in text else
                  "Too many noise floor scale factors" if "noise floor scale" in text else
                  text or "taken")
        why[reason] = why.get(reason, 0) + 1
    say("headers of more copies than ffmpeg takes, every frequency scale: %d; ffmpeg says:"
        % len(copies), sorted(why.items()))


def refused_frames():
    """What ffmpeg (and AudioToolbox) decode after a frame whose SBR data or header ffmpeg
    refuses: frame A has a bare header (3 noise bands), B fails, with or without a header of 4
    noise bands, and the frames after carry no header, or carry one."""
    n = 7
    ha = F.Setup(nb=2, lb=2, lg=2, interp=1, smooth=1)
    hb = F.Setup(nb=3)
    ma, mb = Mono(ha), Mono(hb)
    bare = sp.header(amp=1, start=8, stop=8)
    first = bare + ma.data(0)
    eight = "0" + sp.fixfix(8, 1) + "0" * 80

    def floor31(m):
        grid, dirs, invf, env, noise, harm = m.parts(1)
        return "0" + grid + dirs + invf + env + "11111" + noise[5:] + harm + "0"

    def run(rest):
        return outputs(stream(ha, [first] + rest))

    def later(m, hdr="0"):
        return [hdr + m.data(2)] + ["0" + m.data(f) for f in range(3, n)]

    failures = []
    for label, hdr, m in (("no header", "0", ma), ("B's header", hb.bits, mb)):
        for kind, bad in (("eight envelopes", eight), ("a raw noise floor of 31", floor31(m)),
                          ("data past the element", m.data(1)[:-40])):
            failures.append(("%s, %s" % (label, kind), hdr + bad))
    for start, stop in ((15, 0), (0, 14), (15, 15)):
        failures.append(("a header of start %d stop %d" % (start, stop),
                         sp.header(amp=1, start=start, stop=stop) + ma.data(1)))
    for label, b in failures:
        why = complaint(stream(ha, [first, b]))
        none = run([b] + [None] * (n - 2))
        a_data = run([b] + later(ma))
        b_data = run([b] + later(mb))
        a_again = run([b] + later(ma, bare))
        say("refused frame, %s (ffmpeg: %r):" % (label, why))
        say("    later frames without a header decode as without SBR data: ffmpeg %s, %s; "
            "AudioToolbox %s, %s" % (a_data[0] == none[0], b_data[0] == none[0],
                                     a_data[1] == none[1], b_data[1] == none[1]))
        say("    a header in the next frame brings SBR back: ffmpeg %s" % (
            a_again[0] != none[0] and None not in a_again))
    plain = run(["0" + eight] + later(mb, hb.bits))
    with_b = run([hb.bits + eight] + later(mb, hb.bits))
    say("B's header in the refused frame changes nothing when it comes again in the next: "
        "ffmpeg %s, AudioToolbox %s" % (plain[0] == with_b[0], plain[1] == with_b[1]))
    applied = run([hb.bits + eight] + later(mb))
    say("AudioToolbox decodes later frames without a header as if B's header came again: %s"
        % (applied[1] == with_b[1]))


def write(found):
    rows = sorted(found.items(), key=lambda kv: (len(kv[0]), kv[0]))
    cells = ["(0b%s, %d, %d)" % (k, len(k), v) for k, v in rows]
    lines = [", ".join(cells[i:i + 6]) + "," for i in range(0, len(cells), 6)]
    body = "\n".join("    " + ln for ln in lines)
    text = """//! The code book of a coupled channel pair's noise floor balances across time. Measured from
//! ffmpeg's and Apple's AudioToolbox decoders by `sbr_layout_measure.py`, which wrote this
//! file (`docs/observations/aac-sbr-syntax.md`).

/// Noise floor balances across time: codeword, length, value in steps, shortest first.
#[rustfmt::skip]
pub static NOISE_BALANCE_TIME: [(u32, u8, i8); %d] = [
%s
];
""" % (len(rows), body)
    with open(os.path.join(HERE, "sbr_noise_balance.rs"), "w") as f:
        f.write(text)


def main():
    reserved_bits()
    defaults()
    envelopes()
    extensions()
    balance_steps()
    found = noise_balances()
    check_two_envelopes(found)
    write(found)
    noise_floor_raw()
    header_limits()
    refused_frames()


if __name__ == "__main__":
    main()
