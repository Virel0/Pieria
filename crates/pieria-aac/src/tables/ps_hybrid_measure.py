"""Measures how parametric stereo splits the lowest QMF subbands into hybrid bands and which
parameter band each hybrid band and each other subband follows, with crafted HE-AACv2 frames
decoded by ffmpeg as a black box, and writes ps_hybrid.rs and the hybrid tests' files.

    python3 ps_hybrid_measure.py

docs/observations/aac-ps-hybrid.md records the method and the result. In short: with IID alone,
each channel's subbands are the mono SBR output's, each scaled by its band's gain. In the lowest
subbands the bands meet inside a subband, and the output there is each subband's sequence
through filters of 13 slots, one per hybrid band, scaled by its band's gain and summed. With a
core that repeats every frame, the output repeats too, and over one repeat it is linear in the
filters' taps: least squares over the output's frequency bins gives them.

Parametric stereo is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or
from any decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only; it
takes a few minutes.
"""

import array
import cmath
import math
import os
import random
import subprocess

import ps_probe as pp
import sbr_adjust
import sbr_decode_measure as dm
import sbr_patch
import sbr_probe as sp
from probe import adts

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = os.path.join(HERE, "..", "..", "tests", "files")
FRAMES = 8
READ = 6
SEED = 4100
GAIN = 150
LOW_LINES = 192

# The split, as found: for each IID mode's band count, each split subband's hybrid bands: their
# count Q, the prototype they share, how each is turned (complex: by (2q+1)/2Q of a turn per
# slot; real: by q/2), and the parameter band each follows.
SPLITS = {
    10: [(0, 8, "P8", "c", [0, 0, 1, 1, 1, 1, 0, 0]), (1, 2, "P2", "r", [2, 2]),
         (2, 2, "P2", "r", [3, 3])],
    20: [(0, 8, "P8", "c", [0, 1, 2, 3, 3, 2, 1, 0]), (1, 2, "P2", "r", [5, 4]),
         (2, 2, "P2", "r", [6, 7])],
    34: [(0, 12, "P12", "c", [0, 1, 2, 3, 4, 5, 6, 6, 7, 2, 1, 0]),
         (1, 8, "P8B", "c", [10, 10, 4, 5, 6, 7, 8, 9]),
         (2, 4, "P4", "c", [10, 11, 12, 9]), (3, 4, "P4", "c", [14, 11, 12, 13]),
         (4, 4, "P4", "c", [14, 15, 16, 13])],
}
MODES = {10: 0, 20: 1, 34: 2}
TAPS = 7  # each prototype's taps for slots 0 to 6 from its centre; it is symmetric


def say(*parts):
    print(*parts, flush=True)


def core(rate, top=LOW_LINES, gg=GAIN, seed=SEED):
    """The same core every frame: lines of 1 or -1 below line `top`."""
    return sp.core(seed, gg=gg, rate_index=rate, top=top)


def sbr_bits(ps, header, first, envelope=30, noise=20):
    """One frame's SBR data for `header` (sbr_decode_measure's Header), its extended data
    holding parametric stereo bits `ps`, or none."""
    c = dm.channel(header, dm.grid(0, 1), [[envelope] * header.nh], [[noise] * header.nq])
    s = dm.mono(c, header.bits if first else None)
    if ps is None:
        return s
    body = "10" + ps
    body += "0" * (-len(body) % 8)
    n = len(body) // 8
    return s[:-1] + "1" + (format(n, "04b") if n < 15 else "1111" + format(n - 15, "08b")) + body


def stream(frames, header, rate, sbr=True, **kw):
    out = []
    for i, ps in enumerate(frames):
        x = core(rate, **kw)
        if sbr:
            sp.fill(x, sbr_bits(ps, header, i == 0))
        x.put(7, 3)
        out.append(adts(x.bytes(), rate))
    return b"".join(out)


_DECODED = {}


def decode(data, channels=2):
    """ffmpeg's output as float lists per channel."""
    if data not in _DECODED:
        path = os.path.join(pp.TMP, "hy.aac")
        with open(path, "wb") as f:
            f.write(data)
        p = subprocess.run([pp.FFMPEG, "-hide_banner", "-loglevel", "error", "-c:a", "aac",
                            "-f", "aac", "-i", path, "-f", "f32le", "-"], capture_output=True)
        a = array.array("f")
        a.frombytes(p.stdout[: len(p.stdout) // 4 * 4])
        _DECODED[data] = [list(a[c::channels]) for c in range(channels)]
    return _DECODED[data]


def header_at(rate, **kw):
    """sbr_decode_measure's Header for a core rate other than its own."""
    saved = dm.RATE
    dm.RATE = rate
    try:
        return dm.Header(**kw)
    finally:
        dm.RATE = saved


def frames_for(mode, values, n=FRAMES):
    """n frames of parametric stereo with IID in `mode` (0 to 2) at `values`, a header in
    each."""
    z = [0] * 34
    return [pp.header(iid=mode) + pp_steps(values, z)] * n


def pp_steps(values, previous):
    import ps_layout_measure as lm
    return lm.steps(values, previous, False, "IID_COARSE")


# -- Band maps for the subbands above the split --


def subband_maps():
    """Each subband above the split, and the parameter band whose IID moves it: one band at a
    time at 25 dB, read in every subband up to 63 with a header whose range reaches it."""
    rate = 8
    h = header_at(rate, start=15, stop=15, nb=1, lb=0, lg=3, interp=1, smooth=1)
    maps = {}
    for nb, mode in MODES.items():
        first = 5 if nb == 34 else 3
        levels = [band_levels(rate, h, mode, nb, b) for b in range(nb)]
        owner = []
        for k in range(first, 64):
            best = max(range(nb), key=lambda b: levels[b][k])
            if levels[best][k] < 10:
                raise ValueError("%d bands: subband %d moves with no band" % (nb, k))
            owner.append(best)
        maps[nb] = owner
        say("%d bands: subbands %d to 63 follow bands" % (nb, first), owner)
    return maps


def band_levels(rate, h, mode, nb, b):
    """Every subband's left-to-right level in dB with band b alone at 25 dB."""
    values = [0] * nb
    values[b] = 7
    data = b"".join(adts(_frame(rate, h, ps, i == 0, noise=0).bytes(), rate)
                    for i, ps in enumerate(frames_for(mode, values)))
    left, right = decode(data)
    return [level(left, right, k) or 0.0 for k in range(64)]


def _frame(rate, h, ps, first, noise=20):
    x = core(rate, top=1024, gg=140)
    sp.fill(x, sbr_bits(ps, h, first, noise=noise))
    x.put(7, 3)
    return x


def level(left, right, k):
    """The left-to-right level difference in dB in subband k over frames 5 and 6, or None
    where both are silent."""
    el = er = 0.0
    for f in (5, 6):
        sl, sr = pp.spectrum(left, f), pp.spectrum(right, f)
        el += sum(abs(sl[i]) ** 2 for i in pp.bins([k]))
        er += sum(abs(sr[i]) ** 2 for i in pp.bins([k]))
    if el < 1e-18 and er < 1e-18:
        return None
    return 10 * math.log10(max(el, 1e-30) / max(er, 1e-30))


# -- The hybrid filters --


def periodic(frames):
    """One repeat of each channel of ffmpeg's output for frames over the repeating low core."""
    out = decode(stream(frames, pp.HEADER, dm.RATE))
    start = 2048 * READ
    return [c[start:start + 2048] for c in out]


_SLOTS = []


def core_slots():
    """The low core's 32 subbands in each of the 32 slots of one repeat."""
    if not _SLOTS:
        x = decode(stream([None] * FRAMES, None, dm.RATE, sbr=False), channels=1)[0]
        got = sbr_patch.analysis(x, range(32 * (READ - 1), 32 * READ))
        _SLOTS.extend(got[32 * (READ - 1) + l] for l in range(32))
    return _SLOTS


_GAINS = {}


def gains(mode, value):
    """Each channel's gain for an IID value in coarse steps: every band at that value makes
    each channel the mono output times a gain."""
    if value not in _GAINS:
        mono = periodic([None] * FRAMES)[0]
        out = periodic(frames_for(mode, [value] * [10, 20, 34][mode]))
        mm = sum(v * v for v in mono)
        _GAINS[value] = [sum(a * b for a, b in zip(c, mono)) / mm for c in out]
    return _GAINS[value]


def turn(Q, q, kind, d):
    """Hybrid band q's turn at slot offset d."""
    if kind == "r":
        return math.cos(math.pi * q * d)
    return cmath.exp(1j * math.pi * (2 * q + 1) * d / Q)


_SYNTH = {}


def synthesis(seq, k):
    """The frequency bins 0 to 1024 of one repeat of the real output of subband k carrying
    seq: the synthesis bank's complex output's bins folded, as its real part is the output."""
    key = (k, tuple(seq))
    if key not in _SYNTH:
        c = sbr_adjust.synthesis(seq, k)
        n = len(c)
        bins = {i: (c[i] + c[(n - i) % n].conjugate()) / 2 for i in range(n // 2 + 1)}
        _SYNTH[key] = {i: v for i, v in bins.items() if abs(v) > 1e-12}
    return _SYNTH[key]


def columns(nb, splits, band_gain):
    """For each prototype and tap 0 to 6, the bins its tap adds to a channel whose bands have
    gains band_gain."""
    xs = core_slots()
    out = {}
    for k, Q, proto, kind, bands in splits:
        for t in range(TAPS):
            seq = [0j] * 32
            for l in range(32):
                for q in range(Q):
                    g = band_gain[bands[q]]
                    for d in ((0,) if t == 0 else (t, -t)):
                        seq[l] += g * turn(Q, q, kind, d) * xs[(l - d) % 32][k]
            col = out.setdefault((proto, t), {})
            for i, v in synthesis(seq, k).items():
                col[i] = col.get(i, 0j) + v
    return out


def target(nb, values, band_gain, rest, channel, splits):
    """The bins of one repeat of a channel's split subbands alone: the output, less the mono
    output at the gain every other subband has, plus the split subbands' share of that."""
    y = periodic(frames_for(MODES[nb], values))[channel]
    mono = periodic([None] * FRAMES)[0]
    yb = sp.fft([complex(a - rest * b) for a, b in zip(y, mono)])
    xs = core_slots()
    for k, *_ in splits:
        for i, v in synthesis([xs[l][k] for l in range(32)], k).items():
            yb[i] += rest * v
    return yb


def accumulate(normal, cols, yb, keys):
    """Adds one channel's normal equations for real taps, over bins 0 to 1024."""
    gram, rhs = normal
    for i, a in enumerate(keys):
        ca = cols.get(a, {})
        rhs[i] += sum((v.conjugate() * yb[k]).real for k, v in ca.items())
        for j, b in enumerate(keys):
            cb = cols.get(b, {})
            gram[i][j] += sum((ca[k].conjugate() * cb[k]).real for k in ca if k in cb)


def split_values(nb, splits, rng):
    """IID values: random in the split's bands, 0 in every band a subband above it follows."""
    above = set(_MAPS.get(nb, []))
    inside = {b for *_, bands in splits for b in bands}
    return [rng.randint(-7, 7) if b in inside and b not in above else 0 for b in range(nb)]


_MAPS = {}


def fit(nb, splits, streams=2, seed=1, fixed=None):
    """The prototypes' taps for the split of nb bands, by least squares over `streams` random
    sets of values and both channels; with `fixed` taps, only the misfit. Returns the taps
    (prototype -> list) and the largest misfit against each target's peak bin."""
    rng = random.Random(seed)
    cases = []
    for _ in range(streams):
        values = split_values(nb, splits, rng)
        for channel in range(2):
            band_gain = [gains(MODES[nb], v)[channel] for v in values]
            cases.append((columns(nb, splits, band_gain),
                          target(nb, values, band_gain, 1.0, channel, splits)))
    keys = sorted({k for cols, _ in cases for k, col in cols.items()
                   if max((abs(v) for v in col.values()), default=0) > 1e-9})
    if fixed is None:
        normal = ([[0j] * len(keys) for _ in keys], [0j] * len(keys))
        for cols, yb in cases:
            accumulate(normal, cols, yb, keys)
        w = [v.real for v in sbr_adjust.solve(*normal)]
    else:
        w = [fixed[p][t] for p, t in keys]
    worst = 0.0
    for cols, yb in cases:
        model = [0j] * 1025
        for wi, key in zip(w, keys):
            for i, v in cols[key].items():
                model[i] += wi * v
        peak = max(abs(yb[i]) for i in range(1025))
        worst = max(worst, max(abs(model[i] - yb[i]) for i in range(1025)) / peak)
    taps = {}
    for wi, (p, t) in zip(w, keys):
        taps.setdefault(p, [None] * TAPS)[t] = wi
    return taps, worst


def alternatives(taps):
    """The misfit of splits a little different from the one found, with taps fitted to each:
    each should miss by far more than the found one."""
    swap = [list(s) for s in SPLITS[34]]
    bands = list(swap[0][4])
    bands[3], bands[8] = bands[8], bands[3]
    swap[0] = (*swap[0][:4], bands)
    tries = {
        "34 bands, hybrid bands 3 and 8 of subband 0 swapped": (34, [tuple(s) for s in swap]),
        "20 bands, subband 1's two bands the other way round":
            (20, [SPLITS[20][0], (1, 2, "P2", "r", [4, 5]), SPLITS[20][2]]),
        "20 bands, subband 1 split complex": (20, [SPLITS[20][0], (1, 2, "P2", "c", [5, 4]),
                                                   SPLITS[20][2]]),
        "20 bands, subband 0 split in 4": (20, [(0, 4, "P4", "c", [0, 1, 2, 3])]
                                           + SPLITS[20][1:]),
    }
    for what, (nb, splits) in tries.items():
        say("%s: misfit %.1e" % (what, fit(nb, splits)[1]))


TABLE_NAMES = ["P2", "P4", "P8", "P8B", "P12"]


def rust_table(taps, maps):
    out = ["//! How parametric stereo splits the lowest QMF subbands into hybrid bands, and the",
           "//! parameter band every hybrid band and every other subband follows. Measured from",
           "//! ffmpeg's decoder by `ps_hybrid_measure.py`, which wrote this file",
           "//! (`docs/observations/aac-ps-hybrid.md`).", ""]
    out.append("/// The prototypes the hybrid bands' filters are turned from: each tap's weight at 0")
    out.append("/// to 6 slots from its centre, the same either side; in the order the splits name")
    out.append("/// them. Tap 4 of the third was never observable: its hybrid bands come in pairs")
    out.append("/// whose tap 4 cancels, so it is 0; decorrelation shows it (`PS_HYBRID_P8_TAP_4`).")
    out.append("#[rustfmt::skip]")
    out.append("pub static PS_HYBRID_PROTOTYPES: [[f64; 7]; %d] = [" % len(TABLE_NAMES))
    for name in TABLE_NAMES:
        out.append("    [%s]," % ", ".join("%.10f" % (v or 0.0) for v in taps[name]))
    out.append("];")
    for nb in (20, 34):
        splits = SPLITS[nb]
        out.append("")
        out.append("/// The split of the %s-band setups: subband, hybrid bands, prototype, whether "
                   "turned" % ("10- and 20" if nb == 20 else "34"))
        out.append("/// by complex steps of (2q + 1)/2Q of a turn per slot (else by q/2, real).")
        out.append("pub static PS_HYBRID_SPLIT_%d: [(u8, u8, u8, bool); %d] = [" % (nb, len(splits)))
        for k, Q, proto, kind, _ in splits:
            out.append("    (%d, %d, %d, %s)," % (k, Q, TABLE_NAMES.index(proto),
                                                 "true" if kind == "c" else "false"))
        out.append("];")
    for nb in (10, 20, 34):
        hybrid = [b for *_, bands in SPLITS[nb] for b in bands]
        out.append("")
        out.append("/// The parameter band each hybrid band follows in the %d-band setups." % nb)
        out.append("pub static PS_HYBRID_BANDS_%d: [u8; %d] = %s;" % (nb, len(hybrid), hybrid))
        first = 5 if nb == 34 else 3
        out.append("")
        out.append("/// The parameter band each subband from %d to 63 follows in the %d-band "
                   "setups." % (first, nb))
        out.append("#[rustfmt::skip]")
        out.append("pub static PS_SUBBAND_BANDS_%d: [u8; %d] = %s;" % (nb, 64 - first, maps[nb]))
    with open(os.path.join(HERE, "ps_hybrid.rs"), "w") as f:
        f.write("\n".join(out) + "\n")


TEST_FRAMES = 6
COMPARED = range(2, TEST_FRAMES - 1)


def test_files():
    """The hybrid tests' files: the frames without parametric stereo, cores drawn per frame;
    for 10, 20 and 34 bands, the same frames with IID alone, every band its own value, and
    ffmpeg's output for them in the frames the tests compare (two channels interleaved); and
    the gains each coarse value gives each channel."""
    rng = random.Random(7)
    mono = [None] * TEST_FRAMES
    with open(os.path.join(FILES, "ps-hybrid-mono.aac"), "wb") as f:
        f.write(b"".join(adts(_test_frame(i, ps).bytes(), dm.RATE) for i, ps in enumerate(mono)))
    for nb, mode in MODES.items():
        values = [rng.randint(-7, 7) for _ in range(nb)]
        frames = frames_for(mode, values, TEST_FRAMES)
        data = b"".join(adts(_test_frame(i, ps).bytes(), dm.RATE) for i, ps in enumerate(frames))
        with open(os.path.join(FILES, "ps-hybrid-%d.aac" % nb), "wb") as f:
            f.write(data)
        left, right = decode(data)
        out = array.array("f")
        for i in range(2048 * COMPARED.start, 2048 * COMPARED.stop):
            out.extend((left[i], right[i]))
        with open(os.path.join(FILES, "ps-hybrid-%d-ffmpeg.f32" % nb), "wb") as f:
            f.write(out.tobytes())
        say("%d bands: values %r" % (nb, values))
    with open(os.path.join(FILES, "ps-hybrid-gains.txt"), "w") as f:
        f.write("# Each channel's gain for an IID value in coarse steps, measured by\n"
                "# ps_hybrid_measure.py: value, left, right.\n")
        for v in range(-7, 8):
            left, right = gains(1, v)
            f.write("%d %.9f %.9f\n" % (v, left, right))


def _test_frame(i, ps):
    x = dm.core(dm.SEED + i, 1)
    sp.fill(x, sbr_bits(ps, pp.HEADER, i == 0))
    x.put(7, 3)
    return x


def main():
    maps = subband_maps()
    _MAPS.update(maps)
    taps = {}
    for nb in (20, 34):
        got, worst = fit(nb, SPLITS[nb])
        say("%d bands: taps fitted, misfit %.1e of the largest bin" % (nb, worst))
        taps.update(got)
    for name in TABLE_NAMES:
        say("%s: %s" % (name, ", ".join("-" if v is None else "%.10f" % v for v in taps[name])))
    fixed = {k: [v or 0.0 for v in t] for k, t in taps.items()}
    for nb in (10, 20, 34):
        say("%d bands, with the taps above: misfit %.1e" % (nb, fit(nb, SPLITS[nb], 3, 9,
                                                                    fixed)[1]))
    alternatives(taps)
    rust_table(taps, maps)
    test_files()
    say("wrote ps_hybrid.rs and the test files")


if __name__ == "__main__":
    main()
