"""Observes coupling channel elements with ffmpeg's decoder as a black box, and AudioToolbox's
(`aac_at`) where it decodes them: what a program must list, how the element names its targets
and gain lists, the gain law, where its spectrum joins a target's (around M/S, intensity and
TNS), independent switching, and short windows. Then writes the decoder's test streams and
ffmpeg's output for them.

    python3 cce_measure.py

Prints what it found (docs/observations/aac-coupling.md records it) and writes
crates/pieria-aac/tests/files/cce-*.aac with ffmpeg's output for each (-ffmpeg.f32: every
fourth sample of each channel, the channels one after the other, in the order the program
lists them, ffmpeg's `-channel_order coded`).

Frames are crafted from the syntax recorded in docs/observations/aac-syntax.md and
aac-coupling.md. AAC is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it
or from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only.
"""

import array
import os
import random
import subprocess
import sys
import tempfile

import probe
from probe import Bits, ics_long, ics_short, lines, section
from program_measure import FILES, LONG48, ONE, SF, program, say

# Short-window band edges at 48000 Hz (bands.rs).
SHORT48 = [0, 4, 8, 12, 16, 20, 28, 36, 44, 56, 68, 80, 96, 112, 128]
ZERO = ONE[(0, 0, 0, 0)]
GG = 180


def groups_of(grouping):
    """The window count of each group a short frame's 7 grouping bits make."""
    sizes = [1]
    for i in range(6, -1, -1):
        if grouping >> i & 1:
            sizes[-1] += 1
        else:
            sizes.append(1)
    return sizes


def tns_data(x, filters, short):
    """TNS data after its flag: `filters` is [(length, order, direction, indexes)] for the
    long window, or for the first short window (the others have none); 4-bit coefficients."""
    count_bits, length_bits, order_bits = (1, 4, 3) if short else (2, 6, 5)
    for w in range(8 if short else 1):
        here = filters if w == 0 else []
        x.put(len(here), count_bits)
        if not here:
            continue
        x.put(1, 1)
        for length, order, direction, indexes in here:
            x.put(length, length_bits).put(order, order_bits)
            if order:
                x.put(direction, 1).put(0, 1)
                for i in indexes:
                    x.put(i & 15, 4)


def channel(x, spec, gg=GG, short=False, seq=0, shape=0, grouping=0, tns=None, books=None,
            common=False, sfs=None):
    """A channel stream: `spec` maps (group, band) to the first four lines of that band, book 1
    (the rest zero), or to a list of every quad of the band in each of the group's windows;
    every band's scale factor `gg`, or the steps `sfs` gives by (group, band); `books` maps
    (group, band) to another book (13 noise, 14 and 15 intensity: their value 0). With
    `common` the window information is a pair's, written before."""
    books = dict(books or {})
    coded = dict.fromkeys(spec, 1)
    coded.update(books)
    top = max((b for _, b in coded), default=-1) + 1
    sizes = groups_of(grouping) if short else [1]
    if common:
        x.put(gg, 8)
    else:
        if short:
            ics_short(x, gg, top, grouping, shape)
        else:
            ics_long(x, gg, top, seq, shape)
    for g in range(len(sizes)):
        run = None
        for b in range(top + 1):
            book = coded.get((g, b), 0) if b < top else None
            if run and run[0] != book:
                section(x, run[0], run[1], short)
                run = None
            if book is None:
                break
            run = [book, run[1] + 1] if run else [book, 1]
    noise_first = True
    for g in range(len(sizes)):
        for b in range(top):
            book = coded.get((g, b), 0)
            if book == 13 and noise_first:
                x.put(256, 9)  # the first noise energy: the global gain, plus 256 - 256
                noise_first = False
            elif book:
                x.raw(SF[(sfs or {}).get((g, b), 0)])
    x.put(0, 1)
    x.put(tns is not None, 1)
    if tns is not None:
        tns_data(x, tns, short)
    x.put(0, 1)
    edges = SHORT48 if short else LONG48
    for g, size in enumerate(sizes):
        for b in range(top):
            if coded.get((g, b), 0) != 1:
                continue
            quads = (edges[b + 1] - edges[b]) // 4
            value = spec[(g, b)]
            if isinstance(value, list):
                for q in value:
                    x.raw(ONE[q])
                continue
            for _ in range(size):
                x.raw(ONE[value])
                for _ in range(quads - 1):
                    x.raw(ZERO)


def ms_pair(x, tag, left, right, mask=2, short=False, grouping=0, left_books=None,
            right_books=None, seq=0, shape=0, flags=None, left_kw=None, right_kw=None, **kw):
    """A channel pair with a common window and M/S mask `mask` (2: every band; 1: the bits
    `flags` gives each group, every band by default)."""
    x.put(1, 3).put(tag, 4).put(1, 1)
    coded = list(left) + list(right) + list(left_books or {}) + list(right_books or {})
    top = max(b for _, b in coded) + 1
    if short:
        x.put(0, 1).put(2, 2).put(shape, 1).put(top, 4).put(grouping, 7)
    else:
        x.put(0, 1).put(seq, 2).put(shape, 1).put(top, 6).put(0, 1)
    x.put(mask, 2)
    if mask == 1:
        for g, _ in enumerate(groups_of(grouping) if short else [1]):
            x.put(flags[g] if flags else (1 << top) - 1, top)
    channel(x, left, common=True, short=short, grouping=grouping, books=left_books,
            **dict(kw, **(left_kw or {})))
    channel(x, right, common=True, short=short, grouping=grouping, books=right_books,
            **dict(kw, **(right_kw or {})))


def pair(tag, left, right, **kw):
    def write(x):
        x.put(1, 3).put(tag, 4).put(0, 1)
        channel(x, left, **kw)
        channel(x, right, **kw)
    return write


def single(tag, spec, **kw):
    def write(x):
        x.put(0, 3).put(tag, 4)
        channel(x, spec, **kw)
    return write


def cce(tag=0, ind=0, targets=((1, 0, 1, 1),), domain=0, sign=0, scale=0, spec=None,
        gains=(), raw_gains=None, **kw):
    """A coupling channel element: targets [(is_pair, tag, left, right)], its channel `spec`
    (by default a 1 at band 6's first line), then each gain list after the first: ("c", value)
    a common gain, ("b", [value per coded band]) one per band. `raw_gains` writes those bits
    instead, for counting."""
    def write(x):
        x.put(2, 3).put(tag, 4).put(ind, 1).put(len(targets) - 1, 3)
        for is_pair, t, left, right in targets:
            x.put(is_pair, 1).put(t, 4)
            if is_pair:
                x.put(left, 1).put(right, 1)
        x.put(domain, 1).put(sign, 1).put(scale, 2)
        channel(x, spec if spec is not None else {(0, 6): (1, 0, 0, 0)}, **kw)
        if raw_gains is not None:
            raw_gains(x)
            return
        for kind, v in gains:
            if not ind:
                x.put(kind == "c", 1)
            for d in ([v] if kind == "c" else v):
                x.raw(SF[d])
    return write


def fill(x):
    """A fill element of one byte after the coupling element, so a misread shows as an error."""
    x.put(6, 3).put(1, 4).put(0xA5, 8)


def prog(front=((1, 0),), cc=((0, 0),), **kw):
    return dict(front=list(front), side=[], back=[], lfe=[], cc=list(cc), **kw)


def frame(parts, p=None):
    x = Bits()
    if p:
        program(x, **p)
    for part in parts:
        part(x)
    x.put(7, 3)
    return x.bytes()


def stream(frames, p, cfg=0):
    """ADTS frames, each a list of element writers; the program in the first."""
    return b"".join(probe.adts(frame(f, p if i == 0 else None), 3, cfg)
                    for i, f in enumerate(frames))


def decode(data, decoder="aac"):
    """A decode of an ADTS stream: planar channels (coded order for ffmpeg's), its errors."""
    with tempfile.NamedTemporaryFile(suffix=".aac", delete=False) as f:
        f.write(data)
        path = f.name
    order = ["-channel_order", "coded"] if decoder == "aac" else []
    p = subprocess.run([probe.FFMPEG, "-hide_banner", "-loglevel", "error", *order, "-c:a",
                        decoder, "-f", "aac", "-i", path, "-f", "f32le", "-"],
                       capture_output=True)
    q = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "a", "-show_entries",
                        "stream=channels", "-of", "csv=p=0", path], capture_output=True,
                       text=True)
    os.unlink(path)
    err = sorted({l.split("] ")[-1] for l in p.stderr.decode(errors="replace").splitlines()})
    a = array.array("f")
    a.frombytes(p.stdout[:len(p.stdout) // 4 * 4])
    n = int((q.stdout.split() or ["0"])[0])
    return ([list(a[c::n]) for c in range(n)] if n else []), err


FRAMEWORK = ("Error", "Task", "Terminating", "Could not", "Decode error rate", "Nothing was",
             "Sample rate not set", "Last message")


def why(errors):
    """The decoder's own messages among ffmpeg's, or that it decoded nothing."""
    own = [e for e in errors if not e.strip().startswith(FRAMEWORK)]
    return own[:1] or ["no output"]


def span(ch, f):
    """Frame f's 2048 samples: its transform's reach."""
    return ch[1024 * f:1024 * f + 2048]


def long_lines(ch, f, ks, gg=GG):
    """Lines ks of frame f's long window, in quanta at scale factor gg."""
    u = probe.unit(gg)
    return [round(v / u, 4) for v in lines(span(ch, f), [k for k in ks])]


def short_lines(ch, f, w, ks, gg=GG):
    """Lines ks of short window w of frame f, in quanta."""
    u = probe.unit(gg, True)
    return [round(v / u, 4) for v in lines(span(ch, f), ks, n=256, offset=448 + 128 * w)]


def difference(with_, without):
    """Channel by channel, sample by sample: what an element added."""
    return [[a - b for a, b in zip(c1, c0)] for c1, c0 in zip(with_, without)]


def random_channel(rng, seq, short_bands=8, long_bands=14, grouping=None):
    """A random channel's stream arguments for window sequence `seq`: book 1 on every line of
    the first bands, scale factors stepping by up to 2 within 6 of the global gain, a random
    shape, grouping (unless given) and TNS."""
    short = seq == 2
    if grouping is None:
        grouping = rng.randrange(128) if short else 0
    sizes = groups_of(grouping) if short else [1]
    edges = SHORT48 if short else LONG48
    bands = short_bands if short else long_bands
    spec = {}
    for g, size in enumerate(sizes):
        for b in range(bands):
            quads = (edges[b + 1] - edges[b]) // 4 * size
            spec[(g, b)] = [tuple(rng.choice((-1, 0, 0, 1)) for _ in range(4))
                            for _ in range(quads)]
    sfs = dict(zip(sorted(spec), walk(rng, len(spec))))
    filters = None
    if rng.random() < 0.5:
        order = rng.randrange(1, 4)
        filters = [(rng.randrange(4, 15), order, rng.randrange(2),
                    [rng.randrange(-8, 8) for _ in range(order)])]
    return spec, dict(gg=rng.randrange(150, 165), short=short, seq=0 if short else seq,
                      shape=rng.randrange(2), grouping=grouping, tns=filters, sfs=sfs)


def random_pair(rng, tag, seq):
    """A random channel pair: a common window with random M/S flags, or two windows."""
    left = random_channel(rng, seq)
    if rng.random() < 0.5:
        return pair_of(tag, left, random_channel(rng, seq))
    spec, lk = left
    right, rk = random_channel(rng, seq, grouping=lk["grouping"])
    shared = {k: lk[k] for k in ("short", "seq", "shape", "grouping")}
    own = lambda kw: {k: v for k, v in kw.items() if k not in shared}
    groups = len(groups_of(shared["grouping"])) if shared["short"] else 1
    top = max(b for _, b in spec) + 1
    mask = rng.choice((1, 2))
    flags = [rng.randrange(1 << top) for _ in range(groups)]
    return lambda x: ms_pair(x, tag, spec, right, mask=mask, flags=flags, left_kw=own(lk),
                             right_kw=own(rk), **shared)


def pair_of(tag, left, right):
    def write(x):
        x.put(1, 3).put(tag, 4).put(0, 1)
        channel(x, left[0], **left[1])
        channel(x, right[0], **right[1])
    return write


def walk(rng, n):
    """n per-band gain steps whose running sum stays within -6 to 6."""
    out, v = [], 0
    for _ in range(n):
        d = rng.choice([d for d in (-2, -1, 0, 1, 2) if -6 <= v + d <= 6])
        v += d
        out.append(d)
    return out


def coded_bands(spec, kw):
    """How many bands of a channel have a code book: its per-band gain count."""
    return len(spec) + len(kw.get("books") or {})


SEQUENCES = [0, 0, 1, 2, 3, 0, 1, 2, 2, 3, 0, 0, 0, 1, 2, 3]


def write(name, payloads, cfg=0):
    """Writes the ADTS stream `payloads`, with channel configuration `cfg`, and ffmpeg's decode
    of it: every fourth sample of each channel, the channels one after the other in the order
    the program lists them."""
    data = b"".join(probe.adts(p, 3, cfg) for p in payloads)
    chans, errors = decode(data)
    if errors or not chans or any(len(c) != 1024 * len(payloads) for c in chans):
        sys.exit("%s: ffmpeg gave %s" % (name, errors))
    with open(os.path.join(FILES, "cce-%s.aac" % name), "wb") as f:
        f.write(data)
    planar = array.array("f", [v for c in chans for v in c[::4]])
    with open(os.path.join(FILES, "cce-%s-ffmpeg.f32" % name), "wb") as f:
        f.write(planar.tobytes())
    say("  cce-%s: %d frames, %d channels" % (name, len(payloads), len(chans)))


def streams():
    """The test streams: random channels, every frame with every coupling channel."""
    rng = random.Random(7)
    # Dependent: a single and a pair, two coupling channels. The first, before TNS, names a
    # pair the program lacks (its two lists read past), the pair's channels, then the single,
    # with per-band gains with signs; the second, after TNS, the pair's left at gain 1 and the
    # single at a common gain. Their windows are their own. They come before their targets in
    # some frames.
    p = prog(front=((0, 0), (1, 0)), cc=((0, 0), (0, 1)))
    payloads = []
    for i, seq in enumerate(SEQUENCES):
        s0 = random_channel(rng, seq)
        single_ = lambda x, s0=s0: (x.put(0, 3).put(0, 4), channel(x, s0[0], **s0[1]))
        pair_ = random_pair(rng, 0, seq)
        c0, k0 = random_channel(rng, SEQUENCES[(i + 5) % len(SEQUENCES)], 6, 10)
        n0 = coded_bands(c0, k0)
        g0 = [("b", walk(rng, n0)), ("c", rng.randrange(-4, 5)), ("b", walk(rng, n0)),
              ("c", rng.randrange(-4, 5))]
        first = cce(tag=0, targets=((1, 1, 1, 1), (1, 0, 1, 1), (0, 0, 0, 0)), domain=0, sign=1,
                    scale=1, spec=c0, gains=g0, **k0)
        c1, k1 = random_channel(rng, SEQUENCES[(i + 2) % len(SEQUENCES)], 6, 10)
        second = cce(tag=1, targets=((1, 0, 1, 0), (0, 0, 0, 0)), domain=1, sign=0, scale=3,
                     spec=c1, gains=[("c", rng.randrange(-2, 3))], **k1)
        parts = [single_, pair_, first, second] if i % 3 else [second, single_, first, pair_]
        payloads.append(frame(parts, p if i == 0 else None))
    write("dependent", payloads)
    # Independently switched: two coupling channels on a pair, the first on both channels at
    # gain 1, the second on the right at gain 1 and the left at a common gain, with sign and
    # scale set.
    p = prog(cc=((1, 0), (1, 1)))
    payloads = []
    for i, seq in enumerate(SEQUENCES):
        pair_ = random_pair(rng, 0, SEQUENCES[(i + 3) % len(SEQUENCES)])
        c0, k0 = random_channel(rng, seq, 6, 10)
        c1, k1 = random_channel(rng, SEQUENCES[(i + 1) % len(SEQUENCES)], 6, 10)
        first = cce(tag=0, ind=1, targets=((1, 0, 0, 0),), spec=c0, **k0)
        second = cce(tag=1, ind=1, targets=((1, 0, 0, 1), (1, 0, 1, 0)), sign=1, scale=2,
                     spec=c1, gains=[("c", rng.randrange(-4, 5))], **k1)
        payloads.append(frame([pair_, first, second], p if i == 0 else None))
    write("independent", payloads)
    # Configuration 2, every frame with a program: two front pairs and an independently
    # switched element on the first, then from frame 8 the second pair named a back pair.
    first = prog(front=((1, 0), (1, 1)), cc=((1, 0),))
    second = dict(prog(front=((1, 0),), cc=((1, 0),)), back=[(1, 1)])
    payloads = []
    for i, seq in enumerate(SEQUENCES):
        pairs = [random_pair(rng, t, SEQUENCES[(i + t) % len(SEQUENCES)]) for t in (0, 1)]
        c0, k0 = random_channel(rng, seq, 6, 10)
        element = cce(tag=0, ind=1, targets=((1, 0, 1, 1),), spec=c0,
                      gains=[("c", rng.randrange(-4, 5))], **k0)
        payloads.append(frame(pairs + [element], first if i < 8 else second))
    write("changes", payloads, 2)



# The measurements. Each frame has a pair (tag 0) with a 1 on band 1's first line on the left
# and band 9's on the right, the coupling element under test, and a fill element after it, so
# that a misread shows as an error; the program lists the pair and the coupling element.
TARGET = pair(0, {(0, 1): (1, 0, 0, 0)}, {(0, 9): (1, 0, 0, 0)})


def frames_of(parts, p, n=4, dec="aac"):
    """`n` frames of `parts` behind program `p`, decoded: the channels, or the errors."""
    chans, errors = decode(stream([parts] * n, p), dec)
    return (chans, None) if chans and chans[0] else (None, errors)


def added(parts, p, base=(TARGET,), n=4, dec="aac"):
    """What `parts` added to frames of `base`, sample by sample; or the errors."""
    with_, e = frames_of(list(base) + list(parts) + [fill], p, n, dec)
    without, _ = frames_of(list(base) + [fill], p, n, dec)
    return (difference(with_, without), None) if with_ and without else (None, e)


def at(chans, ks, f=1):
    """Line(s) ks of frame f of each channel."""
    return [long_lines(c, f, ks) for c in chans]


def law(v, scale):
    return 2 ** (-v * 2 ** scale / 8)


def gains():
    """The gain of a common gain and of per-band gains: scale, sign and the values' sum."""
    worst = 0.0
    for scale in range(4):
        for sign in (0, 1):
            for v in (-3, -1, 1, 2, 5):
                d, _ = added([cce(sign=sign, scale=scale, gains=[("c", v)])], prog())
                worst = max(worst, abs(at(d, [24])[1][0] - law(v, scale)))
    say("  common gain, scale 0-3, sign 0-1: law 2^(-v 2^scale / 8), sign no effect; worst "
        "departure %.1e, lines read to 4 decimals" % worst)
    spec = {(0, 2): (1, 0, 0, 0), (0, 6): (1, 0, 0, 0)}
    worst = 0.0
    for sign in (0, 1):
        for steps in ([1, 0], [1, 1], [2, 1], [3, 0], [-1, -2], [5, 2]):
            d, _ = added([cce(sign=sign, scale=1, spec=spec, gains=[("b", steps)])], prog())
            got = at(d, [8, 24])[1]
            for i, v in enumerate([steps[0], sum(steps)]):
                want = law(v >> 1, 1) * (-1 if v & 1 else 1) if sign else law(v, 1)
                worst = max(worst, abs(got[i] - want))
    say("  per-band gains, one per coded band, summed; sign 1: value >> 1, negative when odd; "
        "worst departure %.1e, to 4 decimals" % worst)
    d, e = added([cce(scale=1, spec=spec, gains=[("b", [2] * 7)])], prog())
    say("  one codeword for each band 0-6, where bands 2 and 6 are coded: %s"
        % (why(e) if e else at(d, [8, 24])))
    for scale, steps in ((0, [-30] * 6), (2, [-60] * 6)):
        spec = {(0, b): (1, 0, 0, 0) for b in range(2, 8)}
        d, _ = added([cce(scale=scale, spec=spec, gains=[("b", steps)])], prog())
        say("  per-band steps %s at scale %d: %s" % (steps[0], scale,
            ["%.3g" % v for v in at(d, [LONG48[b] for b in range(2, 8)])[1]]))


def places():
    """Where a dependent element's spectrum joins its targets': around TNS, M/S and
    intensity, and the element's own TNS."""
    tns = [(49, 1, 0, [3])]
    left = {(0, 1): (1, 0, 0, 0), (0, 10): (0, 0, 0, 0)}
    right = {(0, 9): (1, 0, 0, 0), (0, 10): (0, 0, 0, 0)}
    ks = list(range(24, 30))
    def with_tns(x):
        x.put(1, 3).put(0, 4).put(0, 1)
        channel(x, left, tns=tns)
        channel(x, right)
    plain = pair(0, left, right)
    for domain in (0, 1):
        d, _ = added([cce(domain=domain, gains=[("c", 0)])], prog(), (with_tns,))
        say("  domain %d, the left target with TNS (up, order 1): lines 24-29 %s" %
            (domain, at(d, ks)[0]))
        d, _ = added([cce(domain=domain, gains=[("c", 0)], tns=tns)], prog(), (plain,))
        say("  domain %d, TNS in the coupling channel: lines 24-29 %s" % (domain, at(d, ks)[0]))
        ms = lambda x: ms_pair(x, 0, left, right)
        d, _ = added([cce(domain=domain, targets=((1, 0, 1, 0),))], prog(), (ms,))
        say("  domain %d, M/S on every band, the left alone: line 24 %s" %
            (domain, [c[0] for c in at(d, ks)]))
        it = lambda x: ms_pair(x, 0, left, right, mask=0, right_books={(0, 6): 15})
        d, _ = added([cce(domain=domain, targets=((1, 0, 1, 0),))], prog(), (it,))
        say("  domain %d, band 6 intensity on the right, the left alone: line 24 %s" %
            (domain, [c[0] for c in at(d, ks)]))


def missing():
    """A coupling element in one frame of eight: what the frames after it get."""
    one = lambda part: [[]] * 2 + [[part]] + [[]] * 5
    for name, part, p in (("dependent", cce(gains=[("c", 0)]), prog()),
                          ("independent", cce(ind=1, gains=[("c", 0)]), prog(cc=((1, 0),)))):
        with_, _ = decode(stream([[TARGET] + f + [fill] for f in one(part)], p))
        without, _ = decode(stream([[TARGET, fill]] * 8, p))
        d = difference(with_, without)
        say("  %s, in frame 2 alone: line 24 of frames 0-6 %s" %
            (name, [long_lines(d[0], f, [24])[0] for f in range(7)]))


def mono_of(specs):
    """The coupling channel's streams decoded as a mono stream's single channel elements."""
    data = b"".join(probe.adts(frame([single(0, s, **kw)]), 3, 1) for s, kw in specs)
    return decode(data)[0][0]


def independent():
    """Independent switching: the element's own decoded output, at the list's gain."""
    s6, sh = {(0, 6): (1, 0, 0, 0)}, {(0, 3): (1, 0, 0, 0)}
    p = prog(cc=((1, 0),))
    for name, kws, gain_list, want in (
            ("long, both channels", [{}] * 5, [("c", 0)], (1, 1)),
            ("long, both, scale 0 gain 2", [{}] * 5, [("c", 2)], (1, law(2, 0))),
            ("sign 1, scale 3, gain -1", [dict(sign=1, scale=3)] * 4, [("c", -1)], (1, 2)),
            ("long, start, short, stop, long", [{}, dict(seq=1), dict(short=True), dict(seq=3), {}],
             [("c", 0)], (1, 1)),
            ("Kaiser-Bessel-derived, then sine", [dict(shape=1)] * 2 + [{}] * 2, [("c", 0)],
             (1, 1))):
        frames, specs = [], []
        for kw in kws:
            kw = dict(kw)
            sign, scale = kw.pop("sign", 0), kw.pop("scale", 0)
            spec = sh if kw.get("short") else s6
            frames.append([TARGET, cce(ind=1, sign=sign, scale=scale, spec=spec,
                                       gains=gain_list, **kw), fill])
            specs.append((spec, kw))
        with_, _ = decode(stream(frames, p))
        without, _ = decode(stream([[TARGET, fill]] * len(frames), p))
        d = difference(with_, without)
        ref = mono_of(specs)
        worst = max(abs(a - want[c] * b) for c in range(2) for a, b in zip(d[c], ref))
        say("  %-32s added: gain x its own output, worst departure %.1e" % (name, worst))


def windows():
    """Dependent elements whose window differs from their targets', and per-band gains in
    short windows."""
    long_t = TARGET
    short_t = pair(0, {(0, 1): (1, 0, 0, 0)}, {(0, 2): (1, 0, 0, 0)}, short=True)
    two = {(0, 3): (1, 0, 0, 0), (1, 3): (1, 0, 0, 0)}
    d, _ = added([cce(gains=[("c", 0)], short=True, spec=two)], prog(), (long_t,))
    say("  short windows 0 and 1 (line 12 of each) into a long target: long lines 12, 140 %s"
        % [v for v in at(d, [12, 140])[0]])
    d, _ = added([cce(gains=[("c", 0)])], prog(), (short_t,))
    say("  long (line 24) into a short target: short window 0 line 24 %s"
        % [short_lines(c, 1, 0, [24]) for c in d][0])
    spec = {(0, 3): (1, 0, 0, 0), (1, 3): (1, 0, 0, 0), (1, 5): (1, 0, 0, 0)}
    d, _ = added([cce(gains=[("b", [1, 2, 3])], short=True, spec=spec)], prog(), (short_t,))
    say("  per-band steps 1 2 3, groups of one window, bands 3 (groups 0, 1) and 5 (group 1):"
        " %s" % [short_lines(d[1], 1, w, [12, 20]) for w in (0, 1)])
    d, _ = added([cce(gains=[("b", [1, 2])], short=True, grouping=0x70, spec=two)], prog(),
                 (short_t,))
    say("  steps 1 2, groups of 4 windows then 1: window 0-5 line 12 %s"
        % [short_lines(d[1], 1, w, [12])[0] for w in range(6)])


def lists():
    """Targets, gain lists, tags, and AudioToolbox."""
    s0 = single(0, {(0, 2): (1, 0, 0, 0)})
    p3 = prog(front=((0, 0), (1, 0)))
    for name, part in (
            ("pair 0 left, single 0; gain 2", cce(targets=((1, 0, 1, 0), (0, 0, 0, 0)),
                                                    gains=[("c", 2)])),
            ("single 0, pair 0 both; 2, 4", cce(targets=((0, 0, 0, 0), (1, 0, 1, 1)),
                                                 gains=[("c", 2), ("c", 4)])),
            ("pair 0 neither flag, single 0; 8", cce(targets=((1, 0, 0, 0), (0, 0, 0, 0)),
                                                       gains=[("c", 8)]))):
        d, _ = added([part], p3, (s0, TARGET))
        say("  targets %-34s line 24 of single, left, right: %s" %
            (name, [c[0] for c in at(d, [24])]))
    for name, parts, p in (
            ("pair 1 (not in the program) both, pair 0 both; 2, 4, 8",
             [cce(targets=((1, 1, 1, 1), (1, 0, 1, 1)), gains=[("c", 2), ("c", 4), ("c", 8)])],
             prog()),
            ("two elements, each on one side", [cce(tag=0, targets=((1, 0, 1, 0),)),
             cce(tag=1, targets=((1, 0, 0, 1),), spec={(0, 7): (1, 0, 0, 0)})],
             prog(cc=((0, 0), (0, 1)))),
            ("two elements on the left, domains 0 and 1", [cce(tag=0, targets=((1, 0, 1, 0),)),
             cce(tag=1, targets=((1, 0, 1, 0),), domain=1)], prog(cc=((0, 0), (0, 1)))),
            ("tag 1, the program lists 0", [cce(tag=1)], prog()),
            ("the program lists none", [cce(gains=[("c", 0)])], prog(cc=())),
            ("the program lists 0 twice, one element", [cce(gains=[("c", 0)])],
             prog(cc=((0, 0), (0, 0)))),
            ("the same element twice", [cce(), cce()], prog()),
            ("before its target", [], prog()),
            ("program's switching bit 1, element's 0", [cce(gains=[("c", 0)])],
             prog(cc=((1, 0),)))):
        if name == "before its target":
            d, e = added([], p, (cce(gains=[("c", 0)]), TARGET))
            base, _ = frames_of([TARGET, fill], p)
            d = difference(frames_of([cce(gains=[("c", 0)]), TARGET, fill], p)[0], base)
        else:
            d, e = added(parts, p)
        say("  %-56s %s" % (name, [c for c in at(d, [24, 28])] if d else why(e)))
    noise = dict(spec={(0, 6): (1, 0, 0, 0)}, books={(0, 4): 13})
    intensity = dict(spec={(0, 6): (1, 0, 0, 0)}, books={(0, 4): 15})
    for name, kw in (("noise", noise), ("intensity", intensity)):
        for steps in ([1], [1, 2]):
            d, e = added([cce(gains=[("b", steps)], **kw)], prog())
            say("  band 4 %s, band 6 book 1, %d per-band steps: %s" % (
                name, len(steps), [c[1] for c in at(d, [16, 24])] if d else why(e)))
    d, _ = added([cce(gains=[("c", 0)], **noise)], prog())
    say("  the noise band's energy in each channel: %s" %
        ["%.2f" % sum(v * v for v in long_lines(c, 1, range(16, 20))) for c in d])
    chans, e = decode(stream([[TARGET, cce(gains=[("c", 0)]), fill]] * 4, None, 2))
    say("  configuration 2, no program: %s" % (why(e) if not chans[0] else "decoded"))
    for name, part, p in (("dependent", cce(gains=[("c", 0)]), prog()),
                          ("independent", cce(ind=1, gains=[("c", 0)]), prog(cc=((1, 0),)))):
        chans, e = frames_of([TARGET, part, fill], p, dec="aac_at")
        say("  AudioToolbox, %s: %d samples" % (name, len(chans[0]) if chans else 0))
    chans, _ = frames_of([TARGET, fill], prog(), dec="aac_at")
    say("  AudioToolbox, the same program without the element: %d samples" % len(chans[0]))


def changes():
    """A program change in frame 4 of eight, with an independently switched element in every
    frame: frame 4's output against the element's own output continued and started afresh."""
    target = lambda t: pair(t, {(0, 1): (1, 0, 0, 0)}, {(0, 9): (1, 0, 0, 0)})
    s6 = {(0, 6): (1, 0, 0, 0)}
    first = prog(cc=((1, 0),))
    for name, tag, second in (("pair 1, coupling 0", 0, prog(front=((1, 1),), cc=((1, 0),))),
                              ("pair 1, coupling 1", 1, prog(front=((1, 1),), cc=((1, 1),))),
                              ("pair 1, coupling 1 and 0, element 0", 0,
                               prog(front=((1, 1),), cc=((1, 1), (1, 0))))):
        def frames(with_):
            out = []
            for i in range(8):
                t, p = (0, first if i == 0 else None) if i < 4 else (1, second if i == 4 else None)
                parts = [target(t)]
                if with_:
                    parts.append(cce(ind=1, tag=0 if i < 4 else tag, targets=((1, t, 1, 1),),
                                     gains=[("c", 0)]))
                out.append(probe.adts(frame(parts + [fill], p), 3, 0))
            return b"".join(out)
        d = difference(decode(frames(True))[0], decode(frames(False))[0])
        cont = mono_of([(s6, {})] * 8)
        fresh = decode(b"".join(probe.adts(frame([single(0, s6 if i != 3 else {})]), 3, 1)
                                for i in range(8)))[0][0]
        seg = slice(4096, 5120)
        say("  %-38s departure from continued %.1e, from afresh %.1e, frames 4-6 line 24 %s" % (
            name, max(abs(a - b) for a, b in zip(d[0][seg], cont[seg])),
            max(abs(a - b) for a, b in zip(d[0][seg], fresh[seg])),
            [long_lines(d[0], f, [24])[0] for f in (4, 5, 6)]))


def following(spec, cfg=0, ind=1):
    """Eight frames of pair 0 with a coupling element on it where `spec` says: each frame
    (program or None, element there). Returns, by output frame, the largest departure of what
    the element added to the left channel from its own channel decoded as a mono stream with
    silence where it's missing, and whether ffmpeg made any frame an error."""
    s6 = {(0, 6): (1, 0, 0, 0)}
    def stream_(with_):
        out = []
        for p, there in spec:
            parts = [TARGET] + ([cce(ind=ind, gains=[("c", 0)])] if with_ and there else [])
            out.append(probe.adts(frame(parts + [fill], p), 3, cfg))
        return b"".join(out)
    (w, e1), (wo, e0) = decode(stream_(True)), decode(stream_(False))
    if not w or not wo or len(w[0]) != len(wo[0]) or len(w[0]) != 1024 * len(spec):
        return None, why(e1 + e0)
    d = difference(w, wo)[0]
    ref = mono_of([(s6 if there else {}, {}) for _, there in spec])
    return ["%.0e" % max(abs(a - b) for a, b in zip(d[1024 * f:1024 * f + 1024],
                                                    ref[1024 * f:1024 * f + 1024]))
            for f in range(len(spec))], None


def follows():
    """What an element adds when the program changes around it without changing its elements:
    speakers relabelled, the configuration's layout and a program alike, and coupling elements
    coming and going."""
    with_cc, without = prog(cc=((1, 0),)), prog(cc=())
    two = prog(front=((1, 0), (1, 1)), cc=((1, 0),))
    relabel = dict(prog(front=((1, 0),), cc=((1, 0),)), back=[(1, 1)])
    def two_pairs(spec):
        return [([TARGET, pair(1, {(0, 2): (1, 0, 0, 0)}, {(0, 3): (1, 0, 0, 0)})], p, t)
                for p, t in spec]
    cases = (
        ("configuration 2, the program in every frame", [(with_cc, True)] * 8, 2),
        ("configuration 2, the program in frames 2-5", [(None, False)] * 2 +
         [(with_cc, True)] * 4 + [(None, False)] * 2, 2),
        ("configuration 0, coupling added from frame 4", [(without, False)] +
         [(None, False)] * 3 + [(with_cc, True)] + [(None, True)] * 3, 0),
        ("configuration 0, coupling dropped from frame 4", [(with_cc, True)] +
         [(None, True)] * 3 + [(without, False)] + [(None, False)] * 3, 0))
    for name, spec, cfg in cases:
        for ind in (1, 0):
            got, err = following(spec, cfg, ind)
            say("  %-48s %s: %s" % (name, "independent" if ind else "dependent  ",
                                     " ".join(got) if got else err))
    # Speakers relabelled: two front pairs, then the second pair at the back, same tags.
    s6 = {(0, 6): (1, 0, 0, 0)}
    second = pair(1, {(0, 2): (1, 0, 0, 0)}, {(0, 3): (1, 0, 0, 0)})
    for ind in (1, 0):
        def stream_(with_):
            return b"".join(probe.adts(frame([TARGET, second] + (
                [cce(ind=ind, gains=[("c", 0)])] if with_ else []) + [fill],
                two if i == 0 else relabel if i == 4 else None), 3, 0) for i in range(8))
        w, e = decode(stream_(True))
        wo, _ = decode(stream_(False))
        ref = mono_of([(s6, {})] * 8)
        d = difference(w, wo)[0] if w and wo else []
        say("  %-48s %s: %s" % ("front pairs 0, 1, then pair 1 at the back from frame 4",
                                 "independent" if ind else "dependent  ",
                                 " ".join("%.0e" % max(abs(a - b) for a, b in zip(
                                     d[1024 * f:1024 * f + 1024], ref[1024 * f:1024 * f + 1024]))
                                          for f in range(8)) if d else why(e)))


def large():
    """ffmpeg's output for gains near and past f32's range."""
    spec = {(0, b): (1, 0, 0, 0) for b in range(3)}
    for steps, scale in (([-60, -60, -7], 3), ([-30, -2, 0], 3), ([-16, 0, 0], 3)):
        w, e = decode(stream([[TARGET, cce(scale=scale, spec=spec, gg=204,
                                           gains=[("b", steps)]), fill]] * 4, prog()))
        if not w or not w[0]:
            say("  per-band steps %s at scale %d: %s" % (steps, scale, why(e)))
            continue
        right = w[1]
        bad = sum(1 for v in right if v != v or abs(v) == float("inf"))
        say("  per-band steps %s at scale %d: right channel peak %.3g, %d of %d samples not "
            "finite" % (steps, scale, max((abs(v) for v in right if v == v), default=0), bad,
                        len(right)))


def counts():
    """ffprobe's channel counts for programs with coupling elements."""
    from program_measure import described, mka
    s0 = single(0, {(0, 2): (1, 0, 0, 0)})
    for name, p, parts in (
            ("pair 0, one coupling element", prog(), [TARGET, cce(gains=[("c", 0)]), fill]),
            ("single 0, pair 0, two", prog(front=((0, 0), (1, 0)), cc=((0, 0), (1, 1))),
             [s0, TARGET, cce(gains=[("c", 0)]), cce(tag=1, ind=1, gains=[("c", 0)]), fill])):
        x = Bits().put(2, 5).put(3, 4).put(0, 4).put(0, 3)
        program(x, element=False, **p)
        payloads = [frame(parts) for _ in range(3)]
        say("  %-30s Matroska config %s, ADTS %s" % (
            name, described(mka(x.bytes(), payloads, 48000, 2), ".mka")[0],
            described(stream([parts] * 3, p), ".aac")[0]))


def main():
    say("Gains")
    gains()
    say("Where a dependent element is added")
    places()
    say("A frame without the element")
    missing()
    say("Independent switching")
    independent()
    say("Windows")
    windows()
    say("Targets, lists and tags")
    lists()
    say("Program changes")
    changes()
    say("Changes that keep the elements")
    follows()
    say("Large gains")
    large()
    say("Channel counts")
    counts()
    say("Test streams")
    streams()


if __name__ == "__main__":
    main()
