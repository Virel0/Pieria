"""Crafting HE-AAC frames with SBR data and decoding them with the two black-box decoders:
ffmpeg's own (`aac`) and Apple's AudioToolbox through `afconvert`. ffmpeg's `aac_at` wrapper
decodes only the AAC core of an HE-AAC stream, at half the rate, so it can't see SBR at all;
afconvert decodes the whole stream and writes 32-bit floats. Used by sbr_measure.py; standard
library only.

The frames follow the layout recorded in docs/observations/aac-sbr.md: a mono AAC core of 1024
lines with pseudo-random signs (a flat, deterministic spectrum both decoders decode alike), then
a fill element holding the SBR extension, then the end element. Both decoders give stereo for
a mono stream with SBR in ADTS, the same in both channels; channel 0 is read.

Readouts are energies in 64 bands of the output rate, each 1/128 of it wide, which is how the
SBR bands are laid out (aac-sbr.md, "Frequency bands").
"""

import array
import cmath
import math
import os
import random
import subprocess
import tempfile

from probe import Bits, adts, ics_long, section
from syntax import BANDS, BOOKS

FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
AFCONVERT = os.environ.get("AFCONVERT", "afconvert")
DECODERS = ("aac", "at")
FRAME = 2048
# Where a frame's SBR envelopes start in each decoder's output, from frame k's first sample
# 2048 k (aac-sbr.md, "The tools"): AudioToolbox's output leaves out about 1152 samples at the
# start that ffmpeg's has.
OFFSET = {"aac": 320, "at": 320 - 1152}
BOOK1 = {tuple(v): c for c, v in BOOKS[1].items()}
SF_ZERO = [c for c, v in BOOKS["sf"].items() if v == [0]][0]
CORE_RATE = 6  # 24000 Hz: SBR's output is 48000 Hz.


def core(seed, gg=140, rate_index=CORE_RATE, top=512):
    """A single channel element whose lines are 1 or -1, signs drawn from `seed`, in the
    bands below line `top`: the lower half of the core's spectrum, which SBR passes through
    and copies up, leaving nothing above the band where SBR starts."""
    edges = BANDS["LONG"][rate_index]
    max_sfb = max(i for i, e in enumerate(edges) if e <= top)
    rng = random.Random(seed)
    x = Bits()
    x.put(0, 3).put(0, 4)
    ics_long(x, gg, max_sfb)
    section(x, 1, max_sfb)
    for _ in range(max_sfb):
        x.raw(SF_ZERO)
    x.raw("000")
    for _ in range(edges[max_sfb] // 4):
        x.raw(BOOK1[tuple(rng.choice((-1, 1)) for _ in range(4))])
    return x


def fill(x, bits, ext=13):
    """A fill element holding an extension of type `ext` and its bits, padded with zeros to
    whole bytes."""
    body = format(ext, "04b") + bits
    body += "0" * (-len(body) % 8)
    n = len(body) // 8
    x.put(6, 3)
    if n < 15:
        x.put(n, 4)
    else:
        x.put(15, 4).put(n - 14, 8)
    return x.raw(body)


def stream(payloads, gg=140, rate_index=CORE_RATE, seed=0):
    """ADTS frames, each a core then the SBR payload given (None: no fill element)."""
    out = []
    for i, p in enumerate(payloads):
        x = core(seed + i, gg, rate_index)
        if p is not None:
            fill(x, p)
        x.put(7, 3)
        out.append(adts(x.bytes(), rate_index))
    return b"".join(out)


_TMP = tempfile.mkdtemp()


def decode(data, decoder, channels=2):
    """Decodes an ADTS stream; returns its channels as float lists, or None if the decoder
    gave nothing."""
    src = os.path.join(_TMP, "in.aac")
    with open(src, "wb") as f:
        f.write(data)
    if decoder == "aac":
        p = subprocess.run([FFMPEG, "-hide_banner", "-loglevel", "error", "-c:a", "aac", "-f",
                            "aac", "-i", src, "-f", "f32le", "-"], capture_output=True)
        raw = p.stdout
    else:
        dst = os.path.join(_TMP, "out.wav")
        if os.path.exists(dst):
            os.unlink(dst)
        subprocess.run([AFCONVERT, "-f", "WAVE", "-d", "LEF32", src, dst], capture_output=True)
        if not os.path.exists(dst):
            return None
        with open(dst, "rb") as f:
            wav = f.read()
        i = wav.find(b"data")
        raw = wav[i + 8: i + 8 + int.from_bytes(wav[i + 4: i + 8], "little")]
    a = array.array("f")
    a.frombytes(raw[: len(raw) // 4 * 4])
    if not a:
        return None
    return [list(a[c::channels]) for c in range(channels)]


def run(payloads, **kw):
    """Decodes the payloads' stream with both decoders: channel 0 of each, or None where a
    decoder gave fewer frames than it was given (it dropped one it refused)."""
    data = stream(payloads, **kw)
    out = {}
    for d in DECODERS:
        ch = decode(data, d)
        out[d] = ch[0] if ch and len(ch[0]) >= FRAME * len(payloads) else None
    return out


def fft(v):
    n = len(v)
    if n == 1:
        return [complex(v[0])]
    even, odd = fft(v[0::2]), fft(v[1::2])
    tw = [cmath.exp(-2j * math.pi * k / n) * odd[k] for k in range(n // 2)]
    return [even[k] + tw[k] for k in range(n // 2)] + [even[k] - tw[k] for k in range(n // 2)]


_WINDOWS = {}


def window(n):
    """A 4-term Blackman-Harris window: its sidelobes sit 92 dB down, so a band's reading
    holds almost nothing of bands tens of decibels louder."""
    if n not in _WINDOWS:
        a = (0.35875, 0.48829, 0.14128, 0.01168)
        _WINDOWS[n] = [a[0] - a[1] * math.cos(2 * math.pi * (i + 0.5) / n)
                       + a[2] * math.cos(4 * math.pi * (i + 0.5) / n)
                       - a[3] * math.cos(6 * math.pi * (i + 0.5) / n) for i in range(n)]
    return _WINDOWS[n]


def bands(y, start, n=2048, inner=False):
    """Energy in each of 64 equal bands of y[start:start + n]; with `inner`, in the middle
    half of each band only, away from its neighbours' skirts."""
    seg = (y[max(start, 0): start + n] + [0.0] * n)[:n]
    spec = fft([a * b for a, b in zip(seg, window(n))])
    per = n // 128
    lo, hi = (per // 4, per - per // 4) if inner else (0, per)
    return [sum(abs(spec[k * per + j]) ** 2 for j in range(lo, hi)) for k in range(64)]


def span(y, decoder, frame, part=0, parts=1):
    """Band energies over one of `parts` equal time spans of a frame's SBR output, leaving a
    margin at each end for the smoothing between spans."""
    width = FRAME // parts
    margin = width // 8
    n = 1
    while n * 2 <= width - 2 * margin:
        n *= 2
    start = FRAME * frame + OFFSET[decoder] + width * part + (width - n) // 2
    return bands(y, start, n)


def db(v):
    return 10 * math.log10(v + 1e-30)


# -- The SBR extension's fields, in the order aac-sbr.md records them. --

def header(amp=1, start=8, stop=8, xover=0, extra1=None, extra2=None):
    """sbr_header: a 1 (the header flag), then its fields. extra1 is (freq_scale,
    alter_scale, noise_bands), extra2 (limiter_bands, limiter_gains, interpol_freq,
    smoothing_mode)."""
    s = "1" + str(amp) + format(start, "04b") + format(stop, "04b") + format(xover, "03b") + "00"
    s += "1" if extra1 else "0"
    s += "1" if extra2 else "0"
    if extra1:
        s += format(extra1[0], "02b") + str(extra1[1]) + format(extra1[2], "02b")
    if extra2:
        s += (format(extra2[0], "02b") + format(extra2[1], "02b") + str(extra2[2])
              + str(extra2[3]))
    return s


def fixfix(n_env, freq_res):
    """A FIXFIX grid of 1, 2, 4 or 8 envelopes sharing one frequency resolution."""
    return "00" + format(n_env.bit_length() - 1, "02b") + str(freq_res)


def single(grid, dtdf, invf, env, noise, harm=None, ext=None, extra=None):
    """A single channel element's SBR data: no reserved bits unless `extra` (4 bits) is
    given, then the grid, delta directions, inverse filtering modes, envelopes, noise floors,
    sinusoid flags (None: no sinusoids) and extended data (None: none)."""
    s = ("1" + extra) if extra is not None else "0"
    s += grid + dtdf + invf + env + noise
    s += ("1" + harm) if harm is not None else "0"
    s += ("1" + ext) if ext is not None else "0"
    return s


def frames(hdr, data, n=4):
    """n frames of the same SBR data, the first with the header, the rest flagged without."""
    return [hdr + data] + ["0" + data] * (n - 1)


def pair(seed, gg=140, rate_index=CORE_RATE, top=512):
    """A channel pair element without a common window, both channels the `core` lines."""
    one = core(seed, gg, rate_index, top).bits[7:]
    x = Bits()
    x.put(1, 3).put(0, 4).put(0, 1)
    x.bits.extend(one)
    x.bits.extend(one)
    return x


def stereo(payloads, gg=140, rate_index=CORE_RATE, seed=0):
    """ADTS frames of a channel pair, then the SBR payload given."""
    out = []
    for i, p in enumerate(payloads):
        x = pair(seed + i, gg, rate_index)
        if p is not None:
            fill(x, p)
        x.put(7, 3)
        out.append(adts(x.bytes(), rate_index, 2))
    return b"".join(out)


def run_pair(payloads, **kw):
    """As `run`, for channel pairs: (left, right) per decoder, or None."""
    data = stereo(payloads, **kw)
    out = {}
    for d in DECODERS:
        ch = decode(data, d)
        out[d] = tuple(ch) if ch and len(ch[0]) >= FRAME * len(payloads) else None
    return out
