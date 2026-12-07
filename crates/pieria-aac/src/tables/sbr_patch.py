"""Which of the core's subbands SBR copies into each subband of its range, read from crafted
frames for one header (docs/observations/aac-sbr-patches.md). Used by sbr_patch_measure.py;
standard library only.

The high band alone comes from two decodes whose envelopes differ by 5 steps of 3 dB
(sbr_qmf_measure.py): its subbands are copies of the core's, each scaled by a gain that changes
only from envelope to envelope, and turned by a fixed angle. The core is lines of random sign,
new each frame, so each of its subbands is a sequence of its own. Splitting the high band into
subbands with the synthesis bank's taps run backwards, and the core with the analysis bank, a
copy shows as a pair whose sequences match: the source is the core subband whose sequence
correlates with the target's, the correlation over the slots of one envelope at a time, where
the gain holds still.
"""

import cmath
import math
import os
import re

import sbr_probe as sp

HERE = os.path.dirname(os.path.abspath(__file__))
FRAMES = 14
READ = range(4, 8)  # frames read
STEP = 2 ** 2.5      # 5 steps of 3 dB, in amplitude


def load_bank():
    """The measured window and offsets (sbr_qmf.rs)."""
    t = open(os.path.join(HERE, "sbr_qmf.rs")).read()
    body = t.split("SBR_QMF_WINDOW")[1].split("];")[0]
    h = [float(v) for v in re.findall(r"(-?\d\.\d+e[-+]\d+)", body)]
    s = [h[m if m <= 320 else 640 - m] for m in range(641)]

    def const(name):
        return float(re.search(name + r": \w+ = (-?[\d.]+);", t).group(1))

    sign, off = const("SBR_QMF_ANALYSIS_SIGN"), int(const("SBR_QMF_ANALYSIS_OFFSET"))
    a = [sign * s[2 * n + off] for n in range(320)]
    return a, s, int(const("SBR_QMF_ANALYSIS_LAG")), const("SBR_QMF_ANALYSIS_PHASE"), \
        const("SBR_QMF_SYNTHESIS_PHASE")


BANK = load_bank()


def frames(hdr, nlow, nq, base, rate, sbr=True):
    """Random cores, each frame's own; with `sbr`, two envelopes across frequency at `base`
    and noise floors of 30, the least noise ffmpeg takes."""
    env = (format(base, "06b") + "0" * (nlow - 1)) * 2
    floor = (format(30, "05b") + "0" * (nq - 1)) * 2
    data = sp.single(sp.fixfix(2, 0), "0000", "00" * nq, env, floor)
    out = []
    for i in range(FRAMES):
        x = sp.core(2000 + i, rate_index=rate, top=1024)
        if sbr:
            sp.fill(x, (hdr if i == 0 else "0") + data)
        x.put(7, 3)
        out.append(sp.adts(x.bytes(), rate))
    return b"".join(out)


def analysis(x, slots):
    """The core's 32 subbands at each slot, by the measured analysis bank."""
    a, _, lag, alpha, _ = BANK
    rot = [[cmath.exp(1j * math.pi * (k + 0.5) * (n + alpha) / 32) for n in range(320)]
           for k in range(32)]
    out = {}
    for l in slots:
        seg = [a[n] * x[32 * l - lag - n] if 0 <= 32 * l - lag - n < len(x) else 0.0
               for n in range(320)]
        out[l] = [sum(r * v for r, v in zip(rot[k], seg)) for k in range(32)]
    return out


def split(y, slots, subbands):
    """The output's subbands: each slot's taps of the synthesis bank, run backwards."""
    _, s, _, _, beta = BANK
    out = {}
    for t in subbands:
        rot = [s[m] * cmath.exp(-1j * math.pi * (t + 0.5) * (m + beta) / 64)
               for m in range(640)]
        out[t] = {l: sum(r * y[64 * l + m] for m, r in enumerate(rot)
                         if 64 * l + m < len(y)) for l in slots}
    return out


def sources(hdr, nlow, nq, rate, kx, k2, decoder, shift=0):
    """For each subband t from kx to k2, (the core subband it copies, how well it matches,
    the next best match, its level against the loudest), from one decoder's output moved
    `shift` samples later."""
    x = sp.decode(frames(hdr, nlow, nq, 14, rate, False), "aac", channels=1)[0]
    ya = sp.decode(frames(hdr, nlow, nq, 14, rate), decoder)
    yb = sp.decode(frames(hdr, nlow, nq, 19, rate), decoder)
    if not ya or not yb:
        return None
    hf = [0.0] * shift + [(b - a) / (STEP - 1) for a, b in zip(ya[0], yb[0])]
    slots = [32 * f + i for f in READ for i in range(32)]
    xs = analysis(x, slots)
    ys = split(hf, slots, range(kx, k2))
    level = {t: sum(abs(v) ** 2 for v in ys[t].values()) for t in ys}
    loudest = max(level.values()) or 1.0
    out = {}
    for t in range(kx, k2):
        scores = []
        for k in range(32):
            num = den_x = 0.0
            # One envelope at a time: 16 slots, where the gain holds.
            for f in READ:
                for half in (0, 16):
                    ls = [32 * f + half + i for i in range(2, 14)]
                    num += abs(sum(ys[t][l] * xs[l][k].conjugate() for l in ls))
            den_y = math.sqrt(level[t])
            den_x = math.sqrt(sum(abs(xs[l][k]) ** 2 for l in slots))
            scores.append((num / (den_y * den_x + 1e-30), k))
        scores.sort(reverse=True)
        out[t] = (scores[0][1], round(scores[0][0], 3), round(scores[1][0], 3),
                  round(10 * math.log10(level[t] / loudest + 1e-30), 1))
    return out
