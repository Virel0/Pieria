"""Shared tools for measuring MPEG audio layers I and II: writes crafted frames and has two
independent decoders, ffmpeg's (`mp1float`, `mp2float`) and Apple's AudioToolbox (`mp1_at`,
`mp2_at`), run as black boxes through ffmpeg, decode them; and reads a frame's subband samples
back from its output through the synthesis filter bank Layer III's measurements gave
(model.py). Standard library only.

The header is the one docs/observations/mp3-layout.md records from LAME's files, with the layer
field ffmpeg's mp2 encoder writes (docs/observations/mp2-layout.md).
"""

import array
import os
import subprocess
import tempfile

from lab import Bits
from model import Model, invert

FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
# The layer field's value for each layer, as observed.
LAYER_BITS = {1: 3, 2: 2}
# (version bits, sample rate index) -> rate, as observed (mp3-layout.md).
RATES = {
    (3, 0): 44100, (3, 1): 48000, (3, 2): 32000,
    (2, 0): 22050, (2, 1): 24000, (2, 2): 16000,
    (0, 0): 11025, (0, 1): 12000, (0, 2): 8000,
}
VERSION_OF_RATE = {rate: key for key, rate in RATES.items()}
SLOTS = {1: 12, 2: 36}


def decoders(layer):
    return ("mp%dfloat" % layer, "mp%d_at" % layer)


def header(layer, rate, bitrate_index, mode=3, mode_extension=0, padding=0, crc=False):
    version, rate_index = VERSION_OF_RATE[rate]
    bits = Bits()
    bits.put(0x7FF, 11).put(version, 2).put(LAYER_BITS[layer], 2).put(0 if crc else 1, 1)
    bits.put(bitrate_index, 4).put(rate_index, 2).put(padding, 1).put(0, 1)
    bits.put(mode, 2).put(mode_extension, 2).put(0, 1).put(1, 1).put(0, 2)
    return bits


def frame(layer, rate, bitrate_index, length, payload, mode=3, mode_extension=0):
    """A frame of `length` bytes: the header, then the payload bits, then zeros."""
    data = header(layer, rate, bitrate_index, mode, mode_extension).tobytes()
    body = Bits(payload).tobytes()
    room = length - len(data)
    if len(body) > room:
        raise ValueError("payload too large")
    return data + body + bytes(room - len(body))


def decode(data, decoder, channels):
    """Decodes a stream with one decoder: a float array per channel, empty where it decodes
    nothing."""
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "probe.mp2")
        with open(path, "wb") as f:
            f.write(data)
        run = subprocess.run(
            [FFMPEG, "-v", "quiet", "-f", "mp3", "-c:a", decoder, "-i", path, "-f", "f32le",
             "-"], stdout=subprocess.PIPE, check=False)
    pcm = array.array("f")
    pcm.frombytes(run.stdout)
    return [pcm[c::channels] for c in range(channels)]


class SubbandReader:
    """Reads the samples of chosen (subband, slot) pairs of a frame from its output by least
    squares against the filter bank's response to each, the frames around it silent."""

    def __init__(self, pairs, span):
        self.model = Model()
        self.pairs = list(pairs)
        self.span = span
        basis = []
        for s, t in self.pairs:
            out = [0.0] * (span + 512)
            g = self.model.subband_response(s)
            for n in range(512):
                if 32 * t + n < span:
                    out[32 * t + n] += g[n]
            basis.append(out[:span])
        n = len(basis)
        gram = [[sum(a * b for a, b in zip(basis[i], basis[j])) for j in range(n)]
                for i in range(n)]
        inverse = invert(gram)
        self.dual = [[sum(inverse[i][j] * basis[j][k] for j in range(n)) for k in range(span)]
                     for i in range(n)]
        self.basis = basis

    def read(self, output):
        values = [sum(d * x for d, x in zip(row, output)) for row in self.dual]
        fit = [0.0] * self.span
        for v, b in zip(values, self.basis):
            for k in range(self.span):
                fit[k] += v * b[k]
        residual = max((abs(a - b) for a, b in zip(fit, output)), default=0.0)
        return values, residual


SPAN = 1152 + 480


class Steady:
    """Fits a frame's output to one subband held at one value for all its slots, the frames
    around it silent: gives each subband's best value and how much of the output it leaves.
    `part` limits the fit to some of the output samples, as a middle stretch, for speed."""

    def __init__(self, slots=36, subbands=range(32), span=SPAN, part=None):
        model = Model()
        self.part = part or (0, span)
        self.basis = {}
        for k in subbands:
            out = [0.0] * (span + 512)
            g = model.subband_response(k)
            for t in range(slots):
                for n in range(512):
                    out[32 * t + n] += g[n]
            b = out[self.part[0]:self.part[1]]
            self.basis[k] = (b, sum(x * x for x in b))

    def fit(self, seg, k):
        seg = seg[self.part[0]:self.part[1]]
        b, norm = self.basis[k]
        c = sum(x * y for x, y in zip(seg, b)) / norm
        left = max((abs(x - c * y) for x, y in zip(seg, b)), default=0.0)
        return c, left

    def which(self, seg, floor=1e-9):
        """The subband the output is, its value and what's left, or None for silence."""
        if max((abs(x) for x in seg[self.part[0]:self.part[1]]), default=0.0) < floor:
            return None
        best = None
        for k in self.basis:
            c, left = self.fit(seg, k)
            if best is None or left < best[2]:
                best = (k, c, left)
        return best


def run(frames, layer, channels, silent, gap=2):
    """Decodes `frames` with both decoders, each after a silent frame and followed by `gap`
    silent ones, and gives, per decoder, each frame's output per channel (SPAN samples from its
    start, AudioToolbox's moved back by its delay)."""
    data = silent + b"".join(f + silent * gap for f in frames)
    per = 384 if layer == 1 else 1152
    out = {}
    for name in decoders(layer):
        pcm = decode(data, name, channels)
        shift = AT_DELAY[layer] if name.endswith("_at") else 0
        segs = []
        for i in range(len(frames)):
            start = per * (1 + (1 + gap) * i) - shift
            segs.append([list(pcm[c][max(0, start):start + SPAN]) for c in range(channels)])
        out[name] = segs
    return out


# AudioToolbox's output runs ahead of ffmpeg's by its decoder's delay; measure_layers.py checks
# these against crafted frames.
AT_DELAY = {1: 0, 2: 241}
