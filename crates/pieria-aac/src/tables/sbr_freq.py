"""SBR's frequency bands for any header, read from crafted frames: where SBR's range starts
and stops, how many bands it has at each resolution and where their edges sit, and how many
noise floor bands there are (docs/observations/aac-sbr-bands.md). Used by
sbr_freq_measure.py; standard library only.

The core here fills its whole spectrum with lines of 1 or -1, so every output band below the
core's top is flat whatever SBR's range: the bands SBR replaces are those that move when its
envelopes move, and nothing is left empty for SBR to copy from.
"""

import subprocess

import sbr_probe as sp

STEP = 3.0103
BASE = 14
DECODERS = sp.DECODERS
# The 3 dB codewords across frequency for 0, +8 and -8 steps, read from sbr_books.rs.
CODES = {}
# The noise floor codewords across frequency, by value.
NOISE = {}


def load_codes(path):
    import re
    t = open(path).read()
    body = re.search(r"static ENVELOPE_3_FREQUENCY: \[[^=]*= \[(.*?)\];", t, re.S).group(1)
    book = {int(v): c for c, _, v in re.findall(r"\(0b([01]+), (\d+), (-?\d+)\)", body)}
    for v in (0, 8, -8):
        CODES[v] = book[v]
    NOISE.update(noise_codes(path))


def header(start, stop, xover, fs, alter, nb):
    return sp.header(amp=1, start=start, stop=stop, xover=xover, extra1=(fs, alter, nb),
                     extra2=(2, 3, 1, 1))


def envelopes(codes, base, freq_res, nq, raw_floor=16):
    """One frame's data: two envelopes across frequency, each its raw value then `codes`,
    every noise floor band at `raw_floor`, no sinusoids."""
    env = (format(base, "06b") + "".join(codes)) * 2
    floor = format(raw_floor, "05b") + CODES[0] * (nq - 1)
    return sp.single(sp.fixfix(2, freq_res), "0000", "00" * nq, env, floor * 2)


def stream(hdr, first, second, rate):
    """Six frames of `first`, the first with the header, then six of `second`, each half's
    cores the same lines, so the halves differ only by what SBR does."""
    payloads = [hdr + first] + ["0" + first] * 5 + ["0" + second] * 6
    out = []
    for i, p in enumerate(payloads):
        x = sp.core(i % 6, rate_index=rate, top=1024)
        sp.fill(x, p)
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), rate))
    return b"".join(out)


def halves(data, decoders=DECODERS):
    """Band levels (dB, inner half of each 64th) over frames 1-4 and 7-10, per decoder; a
    decoder that dropped frames gives None."""
    out = {}
    for d in decoders:
        ch = sp.decode(data, d)
        if not ch or len(ch[0]) < sp.FRAME * 12:
            out[d] = None
            continue
        y = ch[0]
        out[d] = tuple([sp.db(v) for v in sp.bands(y, sp.FRAME * f + sp.OFFSET[d], 8192,
                                                    inner=True)] for f in (1, 7))
    return out


def moved(pair, steps, slack=0.3, quiet=30):
    """The output bands that moved by `steps` from the first half to the second, within
    `slack`, when no band within `quiet` dB of the loudest moved by anything else; else None. Only bands within 20 dB of
    the loudest that moved count: the band above SBR's last holds the skirt of its filter,
    some 35 dB down, and those beyond a trace some 80 dB down."""
    a, b = pair
    diff = [(b[k] - a[k]) / STEP for k in range(64)]
    mine = [k for k in range(64) if abs(diff[k] - steps) < slack]
    if not mine:
        return None
    loud = max(b) - quiet
    if any(abs(diff[k] - steps) >= slack and abs(diff[k]) > 0.3 and b[k] > loud
           for k in range(64)):
        return None
    top = max(b[k] for k in mine)
    mine = [k for k in mine if b[k] > top - 20]
    if mine != list(range(mine[0], mine[-1] + 1)):
        return None
    return mine


def lands(hdr, n, freq_res, nq, rate, decoders=DECODERS, raw_floor=16, slack=0.3, quiet=30):
    """The output bands SBR covers in each decoder given, when n bands at this resolution and
    nq noise bands read as written in all of them; else None.

    Noise floors of 16 add little noise, so the halves differ by exactly the move; but a
    band no copy reaches holds only that noise, some 28 dB down, and can pass for the skirt
    of the band below. So `cover` reads again with floors of 10, whose noise lifts such a
    band to within 10 dB, at the cost of some spread in the readings, the skirt's most."""
    codes = [CODES[0]] * (n - 1)
    got = halves(stream(hdr, envelopes(codes, BASE, freq_res, nq, raw_floor),
                        envelopes(codes, BASE + 5, freq_res, nq, raw_floor), rate), decoders)
    out = {}
    for d in decoders:
        if got[d] is None:
            return None
        out[d] = moved(got[d], 5, slack, quiet)
        if out[d] is None:
            return None
    return out


def cover(hdr, n, freq_res, rate):
    """The output bands SBR covers in each decoder, read with noise floors of 10 (`lands`).
    They can differ at the top: where SBR's copies of the core don't reach, AudioToolbox
    fills the bands with noise alone and ffmpeg leaves them empty."""
    return lands(hdr, n, freq_res, 1, rate, raw_floor=10, slack=1.5, quiet=20)


def count(hdr, freq_res, nq, rate, first=(), most=50):
    """The band count at a resolution: candidates tried with ffmpeg alone, the first that
    lands then confirmed with both decoders. Returns (count, cover) or None."""
    for n in list(first) + [n for n in range(1, most) if n not in first]:
        if lands(hdr, n, freq_res, nq, rate, ("aac",)) and lands(hdr, n, freq_res, nq, rate):
            got = cover(hdr, n, freq_res, rate)
            return (n, got) if got else None
    return None


def edges(hdr, n, freq_res, nq, rate, cover):
    """Band edges in 64ths of the output rate, per decoder, within the output bands SBR
    covers in that decoder: odd bands 8 steps over even ones in the first half, even bands 8
    steps over odd ones in the second. Each subband belongs to an even band where the second
    half reads louder, to an odd one where the first does; comparing the two halves rather
    than reading levels keeps a subband whose level is off for some other reason (the top of
    a copy of the core, say) in its band. Noise floors of 10 give a subband no copy reaches
    enough noise to read (`lands`)."""
    odd = [CODES[8] if i % 2 == 0 else CODES[-8] for i in range(n - 1)]
    even = [CODES[-8] if i % 2 == 0 else CODES[8] for i in range(n - 1)]
    got = halves(stream(hdr, envelopes(odd, BASE, freq_res, nq, 10),
                        envelopes(even, BASE + 8, freq_res, nq, 10), rate))
    out = {}
    for d in DECODERS:
        if got[d] is None:
            return None
        a, b = got[d]
        found, prev = [cover[d][0]], 1
        for k in range(cover[d][0], cover[d][-1] + 1):
            step = (b[k] - a[k]) / STEP
            if abs(step) < 3:
                return None
            c = 1 if step > 0 else 0
            if c != prev:
                found.append(k)
            prev = c
        out[d] = found + [cover[d][-1] + 1]
    return out


def noise_count(hdr, n_low, rate, most=8):
    """The number of noise floor bands: the count whose inverse filtering bits and floors
    read as written."""
    for nq in range(1, most):
        if lands(hdr, n_low, 0, nq, rate):
            return nq
    return None


def ffmpeg_refusal(hdr, rate):
    """ffmpeg's complaint when it can't set up SBR's bands for a header (it then says "SBR
    reset failed"), or None."""
    data = stream(hdr, envelopes([CODES[0]] * 3, BASE, 0, 1), envelopes([CODES[0]] * 3,
                                                                         BASE, 0, 1), rate)
    p = subprocess.run([sp.FFMPEG, "-hide_banner", "-loglevel", "warning", "-f", "aac", "-i",
                        "-", "-f", "null", "-"], input=data, capture_output=True)
    lines = [line.split("] ")[-1] for line in p.stderr.decode().splitlines()]
    for i, line in enumerate(lines):
        if line.startswith("SBR reset failed"):
            return lines[i - 1] if i else line
    return None


def measure(rate, start, stop, xover=0, fs=2, alter=1, nb=2, first=()):
    """Everything about one header both decoders agree on, as a dict. `first` holds the low
    band counts to try first."""
    rec = {"rate": rate, "start": start, "stop": stop, "xover": xover, "fs": fs,
           "alter": alter, "nb": nb}
    h1 = header(start, stop, xover, fs, alter, 0)
    why = ffmpeg_refusal(h1, rate)
    if why:
        rec["ffmpeg"] = why
        return rec
    low = count(h1, 0, 1, rate, first=first)
    if low is None:
        rec["refused"] = True
        return rec
    high = count(h1, 1, 1, rate, first=(2 * low[0], 2 * low[0] - 1))
    if high is None:
        rec["refused"] = "high"
        return rec
    rec.update(low=low[0], high=high[0],
               cover={d: [c[0], c[-1] + 1] for d, c in low[1].items()})
    rec["nq"] = noise_count(header(start, stop, xover, fs, alter, nb), low[0], rate)
    rec["high_edges"] = edges(h1, high[0], 1, 1, rate, high[1])
    rec["low_edges"] = edges(h1, low[0], 0, 1, rate, low[1])
    if rec["nq"]:
        rec["noise_edges"] = noise_edges(header(start, stop, xover, fs, alter, nb), low[0],
                                         rec["nq"], rate, low[1], NOISE)
    return rec


def noise_codes(path):
    """The noise floor codewords across frequency, by value, from sbr_books.rs."""
    import re
    t = open(path).read()
    body = re.search(r"static NOISE_FREQUENCY: \[[^=]*= \[(.*?)\];", t, re.S).group(1)
    return {int(v): c for c, _, v in re.findall(r"\(0b([01]+), (\d+), (-?\d+)\)", body)}


def noise_levels(hdr, n_low, vals, rate, book):
    """Per decoder, the level (dB) of SBR's noise in each 64th of the output rate, with
    noise floor bands of the values given: the difference between two halves of the same
    frames, which differ only by SBR's noise, drawn afresh."""
    floor = format(vals[0], "05b") + "".join(book[b - a] for a, b in zip(vals, vals[1:]))
    env = (format(BASE, "06b") + CODES[0] * (n_low - 1)) * 2
    data = sp.single(sp.fixfix(2, 0), "0000", "00" * len(vals), env, floor * 2)
    payloads = [hdr + data] + ["0" + data] * 11
    out = []
    for i, p in enumerate(payloads):
        x = sp.core(i % 6, rate_index=rate, top=1024)
        sp.fill(x, p)
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), rate))
    data = b"".join(out)
    got = {}
    for d in DECODERS:
        ch = sp.decode(data, d)
        if not ch or len(ch[0]) < sp.FRAME * 12:
            return None
        y = ch[0]
        s = sp.FRAME + sp.OFFSET[d]
        diff = [y[s + i] - y[s + 6 * sp.FRAME + i] for i in range(8192)]
        got[d] = [sp.db(v) for v in sp.bands(diff, 0, 8192, inner=True)]
    return got


def noise_edges(hdr, n_low, nq, rate, cover, book):
    """The noise floor bands' edges in 64ths of the output rate, per decoder: the bands
    alternately loud (value 4) and quiet (24), then the other way round. Each 64th belongs
    to the band that is loud in the pattern where its noise reads louder; the 64ths beside
    an edge hold some of their loud neighbour's noise either way."""
    a = noise_levels(hdr, n_low, [4 if i % 2 == 0 else 24 for i in range(nq)], rate, book)
    b = noise_levels(hdr, n_low, [24 if i % 2 == 0 else 4 for i in range(nq)], rate, book)
    if a is None or b is None:
        return None
    out = {}
    for d in DECODERS:
        found, prev = [cover[d][0]], 1
        for k in range(cover[d][0], cover[d][-1] + 1):
            if abs(a[d][k] - b[d][k]) < 10:
                return None
            c = 1 if a[d][k] > b[d][k] else 0
            if c != prev:
                found.append(k)
            prev = c
        out[d] = found + [cover[d][-1] + 1]
    return out
