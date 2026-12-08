"""Observes program configurations with ffmpeg's decoder as a black box: which speakers it gives
the channels a program lists, how a frame's elements find their place in it, what a program in
a frame does to the frames after it, and what a decoder keeps when the layout changes. Then
writes the decoder's test streams and ffmpeg's output for them.

    python3 program_measure.py

Prints what it found (docs/observations/aac-program-config.md records it) and writes
crates/pieria-aac/tests/files/program-{order,change,reset}.aac with ffmpeg's output for each
(-ffmpeg.f32: every fourth sample of each channel, the channels one after the other, in the order
the program lists them, ffmpeg's `-channel_order coded`).

Programs and frames are built from the layout docs/observations/aac-setup-data.md observed in
encoders' configs. AAC is defined only by the paid ISO/IEC 14496-3, so nothing here comes from
it or from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library
only; it takes about half a minute.
"""

import array
import itertools
import json
import os
import random
import re
import subprocess
import sys
import tempfile
from multiprocessing import Pool

import probe
from probe import Bits, ics_long, lines, section
from syntax import BOOKS

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = os.path.join(HERE, "..", "..", "tests", "files")
ONE = {tuple(v): c for c, v in BOOKS[1].items()}
SF = {v[0]: c for c, v in BOOKS["sf"].items()}
# Long-window band edges at 48000 Hz (bands.rs).
LONG48 = [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144,
          160, 176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512]
KIND = {"S": 0, "C": 1, "L": 3}


def say(*parts):
    print(*parts, flush=True)


def program(x, front, side, back, lfe, assoc=(), cc=(), mono=None, stereo=None, matrix=None,
            comment=b"", element=True):
    """A program configuration: groups of (pair, tag), low-frequency tags; with its element
    type when `element`, aligned from the start of `x`."""
    if element:
        x.put(5, 3)
    x.put(0, 4).put(1, 2).put(3, 4)
    x.put(len(front), 4).put(len(side), 4).put(len(back), 4).put(len(lfe), 2)
    x.put(len(assoc), 3).put(len(cc), 4)
    for value, width in ((mono, 4), (stereo, 4), (matrix, 3)):
        x.put(value is not None, 1)
        if value is not None:
            x.put(value, width)
    for pair, tag in itertools.chain(front, side, back):
        x.put(pair, 1).put(tag, 4)
    for tag in itertools.chain(lfe, assoc):
        x.put(tag, 4)
    for independent, tag in cc:
        x.put(independent, 1).put(tag, 4)
    x.put(0, -len(x) % 8).put(len(comment), 8)
    for b in comment:
        x.put(b, 8)


def marked(x, c):
    """A channel whose one line is the first of band c, so each channel can be told apart."""
    ics_long(x, 180, c + 1)
    if c:
        section(x, 0, c)
    section(x, 1, 1)
    x.raw(SF[0]).raw("000").raw(ONE[(1, 0, 0, 0)])
    for _ in range((LONG48[c + 1] - LONG48[c]) // 4 - 1):
        x.raw(ONE[(0, 0, 0, 0)])


def noisy(x, rng):
    """A channel of eight bands of random values at a random gain."""
    ics_long(x, rng.randrange(160, 185), 8)
    section(x, 1, 8)
    x.raw(SF[0] * 8).raw("000")
    for _ in range(8):
        x.raw(ONE[tuple(rng.choice((-1, 0, 0, 1)) for _ in range(4))])


def silent(x):
    ics_long(x, 100, 0)
    x.put(0, 3)


def elements(x, els, channel=marked, start=0):
    """Elements (kind, tag) in order, each channel written by `channel`."""
    c = start
    for kind, tag in els:
        x.put(KIND[kind], 3).put(tag, 4)
        if kind == "C":
            x.put(0, 1)
        for _ in range(2 if kind == "C" else 1):
            channel(x, c)
            c += 1
    return c


def frame(els, prog=None, channel=marked):
    x = Bits()
    if prog:
        program(x, **prog)
    elements(x, els, channel)
    x.put(7, 3)
    return x.bytes()


def ffmpeg(stream, coded=True):
    """ffmpeg's decode of an ADTS stream: samples, the layout it named, its messages."""
    with tempfile.NamedTemporaryFile(suffix=".aac", delete=False) as f:
        f.write(stream)
        path = f.name
    order = ["-channel_order", "coded"] if coded else []
    p = subprocess.run([probe.FFMPEG, "-hide_banner", "-loglevel", "info", *order, "-c:a", "aac",
                        "-f", "aac", "-i", path, "-f", "f32le", "-"], capture_output=True)
    q = subprocess.run(["ffprobe", "-v", "error", "-show_frames", "-show_entries",
                        "frame=channels", "-of", "csv=p=0", path], capture_output=True, text=True)
    os.unlink(path)
    err = p.stderr.decode(errors="replace")
    m = re.search(r"Audio: aac[^\n]*?Hz, (.+?), fltp", err)
    a = array.array("f")
    a.frombytes(p.stdout[:len(p.stdout) // 4 * 4])
    errors = sorted({l.split("] ")[-1] for l in err.splitlines() if "[aac @" in l})
    return list(a), (m.group(1) if m else None), errors, [int(v) for v in q.stdout.split()]


LAYOUTS = {}


def names(layout):
    """The speakers ffmpeg's layout names, in its order; UNK for an order it doesn't know."""
    if not LAYOUTS:
        out = subprocess.run([probe.FFMPEG, "-hide_banner", "-layouts"], capture_output=True,
                             text=True).stdout.split("Standard channel layouts:")[1]
        for line in out.splitlines()[2:]:
            p = line.split()
            if len(p) == 2:
                LAYOUTS[p[0]] = p[1].split("+")
    if layout is None:
        return None
    if layout in LAYOUTS:
        return LAYOUTS[layout]
    m = re.match(r"\d+ channels \((.*)\)", layout)
    if m:
        return m.group(1).split("+")
    m = re.match(r"(\d+) channels$", layout)
    return ["UNK"] * int(m.group(1)) if m else [layout]


def speakers(els, prog, frames=3):
    """The speaker ffmpeg gives each channel the program lists, found by its marked line; '?'
    for a channel ffmpeg drops."""
    stream = probe.adts(frame(els, prog), 3, 0) + probe.adts(frame(els), 3, 0) * (frames - 1)
    pcm, layout, _, _ = ffmpeg(stream, coded=False)
    nm = names(layout)
    n = sum(2 if k == "C" else 1 for k, _ in els)
    if not nm or not pcm:
        return None
    out = ["?"] * n
    for c, name in enumerate(nm):
        # Frame 1 (the second) spans samples 1024 to 3072.
        v = lines(pcm[c::len(nm)][1024:3072], [LONG48[i] for i in range(n)])
        best = max(range(n), key=lambda i: abs(v[i]))
        if abs(v[best]) > 1e-4:
            out[best] = name
    return out


def build(f, s, b, l):
    """The program of groups f, s, b (strings of S and C) and l low-frequency channels, tags
    counted per kind, and its elements in the same order."""
    tags = {"S": 0, "C": 0, "L": 0}
    prog = {"front": [], "side": [], "back": [], "lfe": []}
    els = []
    for key, group in (("front", f), ("side", s), ("back", b)):
        for e in group:
            prog[key].append((e == "C", tags[e]))
            els.append((e, tags[e]))
            tags[e] += 1
    for _ in range(l):
        prog["lfe"].append(tags["L"])
        els.append(("L", tags["L"]))
        tags["L"] += 1
    return els, prog


def pairs(group):
    """How many pairs a group makes, each a C or two S in a row; None if it doesn't split."""
    out, i = 0, 0
    while i < len(group):
        if group[i] == "C":
            i += 1
        elif group[i:i + 2] == "SS":
            i += 2
        else:
            return None
        out += 1
    return out


def model(f, s, b, l):
    """The speakers the rule gives (pieria-aac's program.rs), or None where it refuses."""
    out, rest = [], f
    if sum(2 if e == "C" else 1 for e in f) % 2:
        if f[0] != "S":
            return None
        out, rest = ["FC"], f[1:]
    p = pairs(rest)
    if p is None or p > 2:
        return None
    out += [[], ["FL", "FR"], ["FLC", "FRC", "FL", "FR"]][p]
    p = pairs(s)
    if p is None or p > 1:
        return None
    out += ["SL", "SR"] * p
    rest, centre = b, []
    if sum(2 if e == "C" else 1 for e in b) % 2:
        if b[-1] != "S":
            return None
        rest, centre = b[:-1], ["BC"]
    p = pairs(rest)
    if p is None or p > 2 or (p == 2 and s):
        return None
    out += [[], ["BL", "BR"], ["SL", "SR", "BL", "BR"]][p] + centre
    if l > 2:
        return None
    return out + ["LFE", "LFE2"][:l]


def seqs(m):
    for n in range(m + 1):
        yield from itertools.product("SC", repeat=n)


def one(key):
    f, s, b, l = key
    els, prog = build(f, s, b, l)
    return "".join(f), "".join(s), "".join(b), l, speakers(els, prog)


def sweep():
    """Every program of up to three front, side and back elements and one low-frequency channel,
    and up to three front, one side and two back elements with two or three: ffmpeg's speakers
    against the rule's."""
    keys = [k for k in itertools.chain(
        ((f, s, b, l) for f in seqs(3) for s in seqs(3) for b in seqs(3) for l in (0, 1)),
        ((f, s, b, l) for f in seqs(3) for s in seqs(2) for b in seqs(3) for l in (2, 3)))
        if any(k[:3]) or k[3]]
    with Pool() as p:
        found = p.map(one, keys, chunksize=16)
    kinds = {"matched": 0, "refused, ffmpeg drops channels": 0,
             "refused, ffmpeg lays them out otherwise": 0}
    for f, s, b, l, got in found:
        want = model(f, s, b, l)
        if want is not None:
            if want != got:
                sys.exit("%s %s %s %d: ffmpeg %s, the rule %s" % (f, s, b, l, got, want))
            kinds["matched"] += 1
        elif got is None or "?" in got:
            kinds["refused, ffmpeg drops channels"] += 1
        else:
            kinds["refused, ffmpeg lays them out otherwise"] += 1
    say("programs swept: %d; %s" % (len(found), json.dumps(kinds)))


def fields():
    """The fields after the counts, set or long, change neither the speakers nor the frames'
    channels, in a frame and with the frame's elements after it."""
    base = {"front": [(0, 0), (1, 0)], "side": [], "back": [(1, 1)], "lfe": [0]}
    els = [("S", 0), ("C", 0), ("C", 1), ("L", 0)]
    want = speakers(els, base)
    for name, extra in (("mono mixdown", {"mono": 15}), ("stereo mixdown", {"stereo": 9}),
                        ("matrix mixdown", {"matrix": 7}),
                        ("every mixdown", {"mono": 3, "stereo": 5, "matrix": 2}),
                        ("7 associated", {"assoc": list(range(7))}),
                        ("3 coupling", {"cc": [(0, 0), (1, 1), (0, 2)]}),
                        ("a 200-byte comment", {"comment": b"x" * 200})):
        got = speakers(els, dict(base, **extra))
        say("  %-20s %s" % (name, "same" if got == want else got))


def order():
    """How a frame's elements find their place in the program, and what ffmpeg does when one
    is missing or isn't in it."""
    prog = {"front": [(0, 0), (1, 0)], "side": [], "back": [(1, 1)], "lfe": [0]}
    for name, els in (("in the program's order", [("S", 0), ("C", 0), ("C", 1), ("L", 0)]),
                      ("reversed", [("L", 0), ("C", 1), ("C", 0), ("S", 0)]),
                      ("pairs' tags swapped", [("S", 0), ("C", 1), ("C", 0), ("L", 0)]),
                      ("back pair missing", [("S", 0), ("C", 0), ("L", 0)]),
                      ("a single it doesn't name", [("S", 0), ("C", 0), ("C", 1), ("L", 0),
                                                    ("S", 5)])):
        stream = probe.adts(frame(els, prog), 3, 0) + probe.adts(frame(els), 3, 0) * 2
        pcm, layout, errors, _ = ffmpeg(stream)
        got = []
        for c in range(6 if pcm else 0):
            v = lines(pcm[c::6][1024:3072], [LONG48[i] for i in range(6)])
            best = max(range(6), key=lambda i: abs(v[i]))
            got.append(best if abs(v[best]) > 1e-4 else "-")
        say("  %-26s output channels carry frame channels %s %s" % (name, got, errors))


def changes():
    """Each frame's channel count, as ffprobe gives it, when programs come and go."""
    a = {"front": [(1, 0)], "side": [], "back": [], "lfe": []}
    b = {"front": [(0, 0), (1, 0)], "side": [], "back": [], "lfe": []}
    ea, eb = [("C", 0)], [("S", 0), ("C", 0)]
    for name, frames, cfg in (
            ("ADTS 0: a, then b from frame 2", [(ea, a), (ea, None), (eb, b), (eb, None)], 0),
            ("ADTS 0: b's elements without b", [(ea, a), (ea, None), (eb, None)], 0),
            ("ADTS 0: no program at all", [(eb, None)] * 3, 0),
            ("ADTS 2: b in frame 2 only", [(ea, None), (ea, None), (eb, b), (eb, None)], 2),
            ("ADTS 2: b in frames 2 and 3", [(ea, None), (ea, None), (eb, b), (eb, b)], 2),
            ("ADTS 0: a, then b after the channels", [(ea, a), (eb, None)], 0)):
        stream = b"".join(probe.adts(frame(e, p), 3, cfg) for e, p in frames)
        _, _, errors, counts = ffmpeg(stream)
        say("  %-38s channels by frame %s %s" % (name, counts, errors))


def write(name, payloads, cfg=0):
    data = b"".join(probe.adts(p, 3, cfg) for p in payloads)
    pcm, layout, errors, counts = ffmpeg(data)
    n = counts[0]
    # A second program in a frame is read past, with a warning.
    errors = [e for e in errors if not e.startswith("Not evaluating a further")]
    if errors or len(set(counts)) != 1 or len(pcm) != 1024 * n * len(payloads):
        sys.exit("%s: ffmpeg gave %s %s %s" % (name, layout, counts, errors))
    with open(os.path.join(FILES, "program-%s.aac" % name), "wb") as f:
        f.write(data)
    planar = array.array("f", [v for c in range(n) for v in pcm[c::n][::4]])
    with open(os.path.join(FILES, "program-%s-ffmpeg.f32" % name), "wb") as f:
        f.write(planar.tobytes())
    say("  program-%s: %d frames, %d channels" % (name, len(payloads), n))


def streams():
    """The test streams: every frame's channels random."""
    rng = random.Random(5)
    noise = lambda x, c: noisy(x, rng)
    # Ten channels, frames' elements in a new order each time, two programs in the first.
    prog = {"front": [(0, 0), (1, 0)], "side": [(0, 1), (0, 2)], "back": [(1, 1), (0, 3)],
            "lfe": [0, 1]}
    els = [("S", 0), ("C", 0), ("S", 1), ("S", 2), ("C", 1), ("S", 3), ("L", 0), ("L", 1)]
    payloads = []
    for i in range(12):
        x = Bits()
        if i == 0:
            program(x, **prog)
            program(x, front=[(1, 0)], side=[], back=[], lfe=[])
        rng.shuffle(els)
        elements(x, els, noise)
        payloads.append(x.put(7, 3).bytes())
    write("order", payloads)
    # 3.0 whose elements change: S0 C0, then S0 S1 S2, then S1 C3, then S0 C0 again. The n-th
    # element of each kind takes the overlap the n-th of that kind left, kept while a layout
    # lacks it.
    layouts = [({"front": [(0, 0), (1, 0)]}, [("S", 0), ("C", 0)]),
               ({"front": [(0, 0), (0, 1), (0, 2)]}, [("S", 0), ("S", 1), ("S", 2)]),
               ({"front": [(0, 1), (1, 3)]}, [("S", 1), ("C", 3)]),
               ({"front": [(0, 0), (1, 0)]}, [("C", 0), ("S", 0)])]
    payloads = []
    for i in range(16):
        prog, els = layouts[i // 4]
        prog = dict({"side": [], "back": [], "lfe": []}, **prog) if i % 4 == 0 else None
        payloads.append(frame(els, prog, noise))
    write("change", payloads)
    # ADTS with configuration 2: a program in frame 3 names pair 1; the next header lays the
    # frames out by the configuration again.
    payloads = [frame([("C", 0)], None, noise) for _ in range(8)]
    payloads[3] = frame([("C", 1)], {"front": [(1, 1)], "side": [], "back": [], "lfe": []}, noise)
    write("reset", payloads, 2)


def main():
    say("Speakers by program, against the rule")
    sweep()
    say("Fields after the counts")
    fields()
    say("Frames' elements")
    order()
    say("Programs in frames")
    changes()
    say("Test streams")
    streams()


if __name__ == "__main__":
    main()
