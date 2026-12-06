"""SBR's frequency bands, read from crafted frames (used by sbr_measure.py):
docs/observations/aac-sbr.md, "Frequency bands".

For a header, the count of bands at each resolution is found with the ruler of sbr_books.py:
the run of all-zeros codewords after which a raw value lands where it was written. Which output
bands SBR covers is found by moving every envelope up a few steps between two decodes: exactly
the bands SBR makes move, by exactly that much. The edges between SBR's bands come from
envelopes painted alternately high and low, band by band.
"""

import sbr_probe as sp

# 3 dB steps, whose all-zeros codeword is "0"; sbr_measure.py puts the codewords for +8 and -8
# steps here once it has measured them.
CODES = {0: "0"}
STEP = 3.0103
BASE = 14
DECODERS = sp.DECODERS


def frame(hdr, codes_one, codes_two, invf, base=BASE, ruler=None, n=4, freq_res=0):
    """Two envelopes across frequency, of the given codes after their raw values (the
    second's raw value `ruler`, or `base`), with every noise band's floor at 16 and no
    sinusoids."""
    second = format(base if ruler is None else ruler, "06b")
    env = format(base, "06b") + "".join(codes_one) + second + "".join(codes_two)
    floor = "10000" + "0" * (len(invf) // 2 - 1)
    data = sp.single(sp.fixfix(2, freq_res), "0000", invf, env, floor * 2)
    return sp.frames(hdr, data, n)


def levels(o):
    """Each decoder's level (dB) in the middle half of each output band, over four frames."""
    return {d: None if y is None else
            [sp.db(v) for v in sp.bands(y, 2048 + sp.OFFSET[d], 8192, inner=True)]
            for d, y in o.items()}


def moved(a, b, steps):
    """The output bands SBR covers, as both decoders agree: those that moved by `steps` from
    decode a to decode b and sit within 15 dB of the median of them; None when a strong band
    moved by something else (the frame wasn't read as written) or the decoders differ."""
    out = None
    for d in DECODERS:
        if a[d] is None or b[d] is None:
            return None
        diff = [(b[d][k] - a[d][k]) / STEP for k in range(64)]
        mine = [k for k in range(64) if abs(diff[k] - steps) < 0.3]
        if not mine:
            return None
        floor = sorted(b[d][k] for k in mine)[len(mine) // 2] - 15
        if any(abs(diff[k]) > 0.3 and abs(diff[k] - steps) >= 0.3 and b[d][k] > floor
               for k in range(64)):
            return None
        mine = [k for k in mine if b[d][k] > floor]
        if out is not None and mine != out:
            return None
        out = mine
    return out


def lands(hdr, n, freq_res, invf, rate):
    """Whether n bands at this resolution and these inverse filtering bits read as written:
    moving both envelopes' raw values then moves exactly SBR's bands by as much. Returns the
    output bands SBR covers, or None."""
    codes = ["0"] * (n - 1)
    lo = sp.run(frame(hdr, codes, codes, invf, freq_res=freq_res, n=6), rate_index=rate)
    hi = sp.run(frame(hdr, codes, codes, invf, BASE + 5, freq_res=freq_res, n=6),
                rate_index=rate)
    return moved(levels(lo), levels(hi), 5)


def count(hdr, freq_res, invf="00", rate=sp.CORE_RATE, first=(), most=64):
    """The number of bands at a resolution, trying the counts in `first` and then every
    count up to `most`. Returns (bands, the output bands SBR covers), or None."""
    for n in list(first) + [n for n in range(1, most) if n not in first]:
        got = lands(hdr, n, freq_res, invf, rate)
        if got:
            return n, got
    return None


def counts(rate, start, stop, xover, freq_scale, alter, noise_bands, most=64):
    """(low bands, high bands, noise bands, the output bands SBR covers) for a header at a
    core rate index, or None where the decoders don't take it. The band counts are found
    with one noise band (noise bands 0 in the header), then the noise band count from the
    inverse filtering bits that land with the header's own setting."""
    def hdr(nb):
        return sp.header(amp=1, start=start, stop=stop, xover=xover,
                         extra1=(freq_scale, alter, nb), extra2=(2, 3, 1, 1))
    low = count(hdr(0), 0, rate=rate, most=most)
    if low is None:
        return None
    high = count(hdr(0), 1, rate=rate, first=(2 * low[0], 2 * low[0] - 1), most=most)
    if high is None:
        return None
    for nq in range(1, 8):
        if lands(hdr(noise_bands), low[0], 0, "00" * nq, rate):
            return low[0], high[0], nq, low[1]
    return None


def edges(hdr, freq_res, n, cover, invf="00", rate=sp.CORE_RATE):
    """The bands' edges in 64ths of the output rate: every other band 8 steps up, read over
    four frames of it against a flat frame, within the output bands SBR covers (`cover`).
    Returns the edges per decoder."""
    up, down = CODES[8], CODES[-8]
    codes = [up if i % 2 == 0 else down for i in range(n - 1)]
    o = sp.run(frame(hdr, codes, codes, invf, n=6, freq_res=freq_res), rate_index=rate)
    flat = sp.run(frame(hdr, ["0"] * (n - 1), ["0"] * (n - 1), invf, n=6, freq_res=freq_res),
                  rate_index=rate)
    out = {}
    for d in DECODERS:
        if o[d] is None or flat[d] is None:
            return None
        a = sp.bands(o[d], 2048 + sp.OFFSET[d], 8192, inner=True)
        b = sp.bands(flat[d], 2048 + sp.OFFSET[d], 8192, inner=True)
        level = [(sp.db(x) - sp.db(y)) / STEP for x, y in zip(a, b)]
        cls = [1 if v > 4 else (0 if abs(v) < 2 else None) for v in level]
        found, prev = [cover[0]], 0
        for k in range(cover[0], cover[-1] + 1):
            if cls[k] is None:
                return None
            if cls[k] != prev:
                found.append(k)
            prev = cls[k]
        out[d] = found + [cover[-1] + 1]
    return out
