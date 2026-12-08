"""Observes what each AAC tool does to the audio, with crafted frames decoded by both black-box
decoders, ffmpeg's (`aac`) and Apple's AudioToolbox (`aac_at`), and prints what each gave:
mid/side, intensity, noise bands, pulses, the order of the tools, the channel configurations
(those above 7 in Matroska, as only a config carries them), and frames out of range. docs/observations/aac-decoding.md records the results.

    python3 observe.py

Standard library only; it takes about a minute.
"""

import math
import os
import subprocess
import array
import tempfile

import probe
from probe import Bits, DECODERS, ics_long, ics_short, lines, section, unit
from syntax import BOOKS

ONE = {tuple(v): c for c, v in BOOKS[1].items()}
FIVE = {tuple(v): c for c, v in BOOKS[5].items()}
SF = {v[0]: c for c, v in BOOKS["sf"].items()}
BANDS48 = [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64]
GG = 170
LONG48 = [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144,
          160, 176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512, 544, 576, 608, 640,
          672, 704, 736, 768, 800, 832, 864, 896, 928, 1024]


def cpe(mask, flags, channels, gg=GG):
    """A channel pair over len(books) bands, common long window. channels: two lists of
    (book, value, lines): value is a scale factor difference, an intensity position
    difference, or a noise start (9 bits) for a channel's first noise band."""
    x = Bits()
    x.put(1, 3).put(0, 4).put(1, 1)
    x.put(0, 1).put(0, 2).put(0, 1).put(len(channels[0]), 6).put(0, 1).put(mask, 2)
    for f in flags:
        x.put(f, 1)
    for bands in channels:
        x.put(gg, 8)
        for book, _, _ in bands:
            section(x, book, 1)
        first = True
        for book, value, _ in bands:
            if book == 13 and first:
                x.put(value, 9)
                first = False
            elif book:
                x.raw(SF[value])
        x.raw("000")
        for book, _, cw in bands:
            if book == 1:
                x.raw(ONE[cw])
    x.put(7, 3)
    return x.bytes()


def show(name, frames):
    u = unit(GG)
    for d in DECODERS:
        for label, (left, right) in zip(name, probe.stereo(frames, d)):
            print("  %-46s %-6s L %s R %s" % (label, d, [round(v / u, 3) for v in lines(left, range(8))],
                                             [round(v / u, 3) for v in lines(right, range(8))]))


def joint():
    print("Mid/side and intensity: band 0 then band 1, lines 0 to 7, over a quantized 1")
    a, z, b = (1, 0, 0, 0), (0, 0, 0, 0), (0, 1, 0, 0)
    cases = [
        ("M/S mask 0", cpe(0, [], [[(1, 0, a), (1, 0, a)], [(1, 0, b), (1, 0, b)]])),
        ("M/S mask 1, band 1 flagged", cpe(1, [0, 1], [[(1, 0, a), (1, 0, a)], [(1, 0, b), (1, 0, b)]])),
        ("M/S mask 2", cpe(2, [], [[(1, 0, a), (1, 0, a)], [(1, 0, b), (1, 0, b)]])),
        ("M/S flagged, left band 1 noise", cpe(1, [0, 1], [[(1, 0, z), (13, 256, None)], [(1, 0, z), (1, 0, b)]])),
        ("M/S flagged, left band 1 empty (book 0)", cpe(1, [0, 1], [[(1, 0, z), (0, 0, None)], [(1, 0, z), (1, 0, b)]])),
    ]
    for book in (15, 14):
        for mask, flags in ((0, []), (1, [0, 1]), (2, [])):
            for pos in (0, 1, 4, -4):
                cases.append(("intensity book %d, position %d, mask %d" % (book, pos, mask),
                              cpe(mask, flags, [[(1, 0, a), (1, 0, a)], [(1, 0, z), (book, pos, None)]])))
    show([n for n, _ in cases], [f for _, f in cases])


def running_values():
    print("Scale factors, intensity positions and noise energies in one channel")
    x = Bits()
    x.put(1, 3).put(0, 4).put(1, 1).put(0, 1).put(0, 2).put(0, 1).put(6, 6).put(0, 1).put(0, 2)
    x.put(GG, 8)
    section(x, 1, 6)
    x.raw(SF[0] * 6).raw("000").raw(ONE[(1, 0, 0, 0)] * 6)
    x.put(GG, 8)
    for book in (1, 15, 13, 1, 15, 13):
        section(x, book, 1)
    x.raw(SF[-3]).raw(SF[2]).put(256 - 40, 9).raw(SF[5]).raw(SF[4]).raw(SF[-6]).raw("000")
    x.raw(ONE[(0, 1, 0, 0)]).raw(ONE[(0, 0, 1, 0)]).put(7, 3)
    want = {"band 0 line 1": 2 ** (-3 / 4), "band 1 line 4": 2 ** (-2 / 4),
            "band 3 line 14": 2 ** (2 / 4), "band 4 line 16": 2 ** (-6 / 4)}
    at = {"band 0 line 1": 1, "band 1 line 4": 4, "band 3 line 14": 14, "band 4 line 16": 16}
    for d in DECODERS:
        left, right = probe.stereo([x.bytes()], d)[0]
        v = lines(right, range(24))
        e2 = sum(c * c for c in lines(right, range(BANDS48[2], BANDS48[3])))
        e5 = sum(c * c for c in lines(right, range(BANDS48[5], BANDS48[6])))
        got = ", ".join("%s %.4f (expected %.4f)" % (k, v[at[k]] / unit(GG), want[k]) for k in want)
        print("  %-6s %s; noise log2 energy %.3f and %.3f (expected %.1f and %.1f)"
              % (d, got, math.log2(e2), math.log2(e5), (GG + 216 - 446) / 2, (GG + 210 - 446) / 2))


def noise():
    print("Noise bands: log2 of each band's energy against (gain + start - 446) / 2")
    for gg, first, band in ((140, 256, 10), (140, 300, 10), (150, 290, 0), (150, 290, 30), (150, 290, 48)):
        x = Bits()
        x.put(0, 3).put(0, 4)
        ics_long(x, gg, band + 1)
        if band:
            section(x, 0, band)
        section(x, 13, 1)
        x.put(first, 9).raw("000").put(7, 3)
        edges = LONG48
        for d in DECODERS:
            y = probe.mono([x.bytes()], d)[0]
            e = sum(c * c for c in lines(y, range(edges[band], edges[band + 1])))
            print("  gain %d start %d band %d (%d lines) %-6s %.3f expected %.1f"
                  % (gg, first, band, edges[band + 1] - edges[band], d, math.log2(e), (gg + first - 446) / 2))
    short = [0, 4, 8, 12, 16, 20, 28]
    for grouping, groups, name in ((0, 8, "one window"), (0b1100000, 6, "a group of three")):
        x = Bits()
        x.put(0, 3).put(0, 4)
        ics_short(x, 130, 6, grouping)
        for g in range(groups):
            if g == 0:
                section(x, 0, 5, True)
                section(x, 13, 1, True)
            else:
                section(x, 0, 6, True)
        x.put(290, 9).raw("000").put(7, 3)
        for d in DECODERS:
            y = probe.mono([x.bytes()], d)[0]
            es = []
            for w in range(4):
                e = sum(c * c for c in lines(y, range(short[5], short[6]), 256, 448 + 128 * w))
                es.append("%.2f" % math.log2(e) if e > 1e-12 else "silent")
            print("  short windows, %-16s %-6s windows 0 to 3: %s (expected %.1f where noise)"
                  % (name, d, ", ".join(es), (130 + 290 - 446) / 2 + 6))
    print("Noise in both channels of a pair: correlation of the two")
    for mask, flags in ((0, []), (1, [1]), (2, [])):
        f = cpe(mask, flags, [[(13, 270, None)], [(13, 270, None)]], gg=150)
        for d in DECODERS:
            left, right = probe.stereo([f], d)[0]
            cl, cr = lines(left, range(4)), lines(right, range(4))
            corr = sum(a * b for a, b in zip(cl, cr)) / math.sqrt(sum(a * a for a in cl) * sum(b * b for b in cr))
            print("  mask %d %-6s correlation %.3f" % (mask, d, corr))


def pulses():
    print("Pulses: quantized values of lines 20 to 25 and 43, band 5 starting at line 20")
    values = [0] * 56
    values[20], values[21], values[25] = 3, -2, 1
    for start, pulse in ((5, [(0, 1)]), (5, [(1, 2)]), (5, [(2, 3)]), (5, [(0, 1), (1, 1), (4, 2), (0, 5)]),
                         (3, [(31, 15)])):
        x = Bits()
        x.put(0, 3).put(0, 4)
        ics_long(x, 172, 12)
        section(x, 5, 12)
        x.raw(SF[0] * 12).put(1, 1).put(len(pulse) - 1, 2).put(start, 6)
        for off, amp in pulse:
            x.put(off, 5).put(amp, 4)
        x.put(0, 2)
        for i in range(0, 56, 2):
            x.raw(FIVE[(values[i], values[i + 1])])
        x.put(7, 3)
        for d in DECODERS:
            y = probe.mono([x.bytes()], d)[0]
            q = probe.quantized(lines(y, list(range(20, 26)) + [43]), 172)
            print("  start band %d, pulses %-30s %-6s %s" % (start, pulse, d, [round(v, 2) for v in q]))


def order():
    print("TNS after the stereo tools: an order-1 filter on one channel")
    z = (0, 0, 0, 0)

    def pair(ms, left, right, tns_left):
        x = Bits()
        x.put(1, 3).put(0, 4).put(1, 1).put(0, 1).put(0, 2).put(0, 1).put(2, 6).put(0, 1)
        x.put(2 if ms else 0, 2)
        for (books, cws), tns in ((left, tns_left), (right, not tns_left)):
            x.put(176, 8)
            for b in books:
                section(x, b, 1)
            x.raw("".join(SF[0] for b in books if b))
            x.put(0, 1)
            if tns:
                x.put(1, 1).put(1, 2).put(1, 1).put(49, 6).put(1, 5).put(0, 1).put(0, 1).put(5, 4)
            else:
                x.put(0, 1)
            x.put(0, 1)
            for c in cws:
                x.raw(ONE[c])
        x.put(7, 3)
        return x.bytes()
    cases = [("M/S, TNS on the first channel", pair(True, ([1, 1], [(1, 0, 0, 0), z]), ([1, 1], [z, (1, 0, 0, 0)]), True)),
             ("intensity, TNS on the left", pair(False, ([1, 1], [(1, 0, 0, 0), (1, 0, 0, 0)]), ([0, 15], []), True)),
             ("intensity, TNS on the right", pair(False, ([1, 1], [(1, 0, 0, 0), (1, 0, 0, 0)]), ([0, 15], []), False))]
    for d in DECODERS:
        for (name, _), (left, right) in zip(cases, probe.stereo([f for _, f in cases], d)):
            u = unit(176)
            print("  %-32s %-6s L %s R %s" % (name, d, [round(v / u, 3) for v in lines(left, range(8))],
                                             [round(v / u, 3) for v in lines(right, range(8))]))


def decode_file(data, suffix, decoder):
    """A file's decode to interleaved float samples, and ffprobe's channel layout for it."""
    with tempfile.NamedTemporaryFile(suffix=suffix, delete=False) as f:
        f.write(data)
        path = f.name
    p = subprocess.run([probe.FFMPEG, "-hide_banner", "-loglevel", "error", "-c:a", decoder, "-i",
                        path, "-f", "f32le", "-"], capture_output=True)
    q = subprocess.run(["ffprobe", "-v", "error", "-c:a", decoder, "-i", path, "-show_entries",
                        "stream=channel_layout", "-of", "csv=p=0"], capture_output=True)
    os.unlink(path)
    a = array.array("f")
    a.frombytes(p.stdout[: len(p.stdout) // 4 * 4])
    return list(a), q.stdout.decode().strip()


def configurations():
    """Each configuration's elements in order, tags counted per kind: those up to 7 in ADTS, those
    above in Matroska, whose config alone carries them; 8 to 10 and 13 tried with 7's elements."""
    from program_measure import mka
    print("Channel configurations: the coded channel (0 first) each output channel carries")
    layouts = {1: "S", 2: "C", 3: "SC", 4: "SCS", 5: "SCC", 6: "SCCL", 7: "SCCCL", 8: "SCCCL",
               9: "SCCCL", 10: "SCCCL", 11: "SCCSL", 12: "SCCCL", 13: "SCCCL"}
    for configuration, layout in layouts.items():
        x = Bits()
        tags, ch = {"S": 0, "C": 0, "L": 0}, 0

        def channel(c):
            ics_long(x, 180, c + 1)
            if c:
                section(x, 0, c)
            section(x, 1, 1)
            x.raw(SF[0]).raw("000").raw(ONE[(1, 0, 0, 0)])
        for e in layout:
            x.put({"S": 0, "C": 1, "L": 3}[e], 3).put(tags[e], 4)
            tags[e] += 1
            if e == "C":
                x.put(0, 1)
                channel(ch)
                channel(ch + 1)
                ch += 2
            else:
                channel(ch)
                ch += 1
        x.put(7, 3)
        config = Bits().put(2, 5).put(3, 4).put(configuration, 4).put(0, 3).bytes()
        for d in DECODERS:
            if configuration <= 7:
                pcm, layout_name = decode_file(probe.adts(x.bytes(), 3, configuration) * 3,
                                               ".aac", d)
            else:
                pcm, layout_name = decode_file(mka(config, [x.bytes()] * 3, 48000, ch), ".mka", d)
            n = len(pcm) // 3072 if pcm else 0
            if n == 0:
                print("  configuration %d %-6s decodes nothing" % (configuration, d))
                continue
            order = []
            for c in range(n):
                y = pcm[c::n][1024:3072]
                v = lines(y, [4 * i for i in range(ch)])
                order.append(max(range(ch), key=lambda i: abs(v[i])))
            print("  configuration %d (%s) %-6s %-22s %s" % (configuration, layout, d, layout_name, order))


def ranges():
    print("Frames out of range: decoded (line 0 of band 0, over a quantized 1) or refused")
    def frame(diffs, gg):
        x = Bits()
        x.put(0, 3).put(0, 4)
        ics_long(x, gg, len(diffs))
        section(x, 1, len(diffs))
        x.raw("".join(SF[d] for d in diffs)).raw("000").raw(ONE[(1, 0, 0, 0)] * len(diffs)).put(7, 3)
        return x.bytes()
    for name, diffs in (("scale factors up to 255", (0, 60, 15)), ("a scale factor of 256", (0, 60, 16)),
                        ("scale factors down to 0", (0, -60, -60, -60)), ("a scale factor of -1", (0, -60, -60, -60, -1))):
        got = []
        for d in DECODERS:
            y = probe.mono([frame(diffs, 180)], d)[0]
            got.append("%s %s" % (d, "refused" if y is None else "decoded"))
        print("  %-26s %s" % (name, ", ".join(got)))


def main():
    joint()
    running_values()
    noise()
    pulses()
    order()
    configurations()
    ranges()


if __name__ == "__main__":
    main()
