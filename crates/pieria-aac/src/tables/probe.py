"""Crafting AAC frames and decoding them with the two black-box decoders: ffmpeg's own (`aac`)
and Apple's AudioToolbox through ffmpeg (`aac_at`). Used by measure.py; standard library only.

Every frame here is built from the syntax recorded in docs/observations/aac-syntax.md. Decoded
PCM is read back into MDCT lines by projecting it onto the windowed cosines of the transform
(docs/observations/aac-tables.md, "The transform"), which for one frame between silent ones are
orthogonal, so each line is one dot product.
"""

import array
import math
import os
import subprocess
import tempfile

FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
DECODERS = ("aac", "aac_at")
# The sample rate indexes, as docs/observations/aac-setup-data.md observed them.
RATES = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350]


class Bits:
    """A bit writer, most significant bit first."""

    def __init__(self):
        self.bits = []

    def put(self, value, n):
        self.bits.extend((value >> i) & 1 for i in range(n - 1, -1, -1))
        return self

    def raw(self, text):
        self.bits.extend(int(c) for c in text)
        return self

    def __len__(self):
        return len(self.bits)

    def bytes(self):
        bits = self.bits + [0] * (-len(self.bits) % 8)
        return bytes(int("".join(map(str, bits[i:i + 8])), 2) for i in range(0, len(bits), 8))


def adts(payload, rate_index=3, channels=1):
    """An ADTS frame (no CRC, AAC LC) around one raw data block."""
    h = Bits()
    h.put(0xFFF, 12).put(0, 1).put(0, 2).put(1, 1).put(1, 2).put(rate_index, 4).put(0, 1)
    h.put(channels, 3).put(0, 4).put(len(payload) + 7, 13).put(0x7FF, 11).put(0, 2)
    return h.bytes() + payload


def section(x, book, n, short=False):
    """A section of `n` bands with code book `book`; its length escaped as observed: the
    largest field value (31, or 7 in short windows) adds itself and another field follows."""
    bits, esc = (3, 7) if short else (5, 31)
    x.put(book, 4)
    while n >= esc:
        x.put(esc, bits)
        n -= esc
    x.put(n, bits)


def ics_long(x, gg, max_sfb, seq=0, shape=0):
    """global_gain and ics_info of a long-window channel, with no predictor."""
    x.put(gg, 8).put(0, 1).put(seq, 2).put(shape, 1).put(max_sfb, 6).put(0, 1)


def ics_short(x, gg, max_sfb, grouping=0, shape=0):
    """global_gain and ics_info of an eight-short-window channel."""
    x.put(gg, 8).put(0, 1).put(2, 2).put(shape, 1).put(max_sfb, 4).put(grouping, 7)


def silent_sce(shape=0, seq=0):
    """A channel element with no bands: silence, with the given window shape and sequence."""
    x = Bits()
    x.put(0, 3).put(0, 4)
    if seq == 2:
        ics_short(x, 100, 0, 0, shape)
    else:
        ics_long(x, 100, 0, seq, shape)
    x.put(0, 3).put(7, 3)
    return x.bytes()


def silent_cpe():
    """Two channels of silence in a channel pair element."""
    x = Bits()
    x.put(1, 3).put(0, 4).put(0, 1)
    for _ in range(2):
        ics_long(x, 100, 0)
        x.put(0, 3)
    x.put(7, 3)
    return x.bytes()


def run(stream, decoder):
    """Decodes an ADTS stream to interleaved float samples; returns them and ffmpeg's messages."""
    with tempfile.NamedTemporaryFile(suffix=".aac", delete=False) as f:
        f.write(stream)
        path = f.name
    try:
        p = subprocess.run(
            [FFMPEG, "-hide_banner", "-loglevel", "error", "-c:a", decoder, "-f", "aac", "-i",
             path, "-f", "f32le", "-"], capture_output=True)
    finally:
        os.unlink(path)
    a = array.array("f")
    a.frombytes(p.stdout[: len(p.stdout) // 4 * 4])
    return list(a), p.stderr.decode(errors="replace")


def mono(payloads, decoder, rate_index=3, before=None, after=None):
    """Each payload as one frame between silent ones; returns the 2048 samples each frame's
    transform reaches, or None for a frame that didn't decode (a decoder drops those)."""
    pre = adts(before or silent_sce(), rate_index)
    post = adts(after or silent_sce(), rate_index)
    stream = b"".join(pre + adts(p, rate_index) + post for p in payloads)
    pcm, _ = run(stream, decoder)
    if len(pcm) == 3072 * len(payloads):
        return [pcm[3072 * i + 1024: 3072 * i + 3072] for i in range(len(payloads))]
    if len(payloads) == 1:
        return [None]
    # Some frame failed: decode each alone to tell which.
    out = []
    for p in payloads:
        out += mono([p], decoder, rate_index, before, after)
    return out


def stereo(payloads, decoder, rate_index=3):
    """As `mono`, for channel pair frames: (left, right) spans, or None."""
    sil = adts(silent_cpe(), rate_index, 2)
    stream = b"".join(sil + adts(p, rate_index, 2) + sil for p in payloads)
    pcm, _ = run(stream, decoder)
    if len(pcm) != 6144 * len(payloads):
        if len(payloads) == 1:
            return [None]
        return [x for p in payloads for x in stereo([p], decoder, rate_index)]
    out = []
    for i in range(len(payloads)):
        seg = pcm[6144 * i + 2048: 6144 * i + 6144]
        out.append((seg[0::2], seg[1::2]))
    return out


def window_sine(n):
    return [math.sin(math.pi * (i + 0.5) / n) for i in range(n)]


def carrier(k, n, offset=0, total=2048):
    """The cosine of line k of an n-sample transform, placed at `offset` in `total` samples."""
    n0 = n / 4 + 0.5
    out = [0.0] * total
    for i in range(n):
        out[offset + i] = math.cos(2 * math.pi / n * (i + n0) * (k + 0.5))
    return out


_BASES = {}


def basis(k, n=2048, offset=0):
    """Line k's windowed cosine, sine window, as one frame between silent ones decodes it."""
    key = (k, n, offset)
    if key not in _BASES:
        w = window_sine(n)
        c = carrier(k, n, offset)
        b = [0.0] * 2048
        for i in range(n):
            b[offset + i] = w[i] * c[offset + i]
        _BASES[key] = (b, sum(v * v for v in b))
    return _BASES[key]


def lines(y, ks, n=2048, offset=0):
    """The value of each line in `ks` in the decoded span y."""
    out = []
    for k in ks:
        b, norm = basis(k, n, offset)
        out.append(sum(a * c for a, c in zip(y, b)) / norm)
    return out


def unit(gg, short=False):
    """A line's value for a quantized 1 at scale factor gg: 2^((gg - 200) / 4), eight times
    that in a short window (aac-tables.md, "The transform")."""
    return (8.0 if short else 1.0) * 2.0 ** ((gg - 200) / 4)


def quantized(values, gg, short=False):
    """Line values back to quantized values through the observed |q|^(4/3) law."""
    u = unit(gg, short)
    return [math.copysign((abs(v) / u) ** 0.75, v) for v in values]
