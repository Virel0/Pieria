"""Crafts ALAC frames the encoders never write, has ffmpeg's and Apple's decoders decode each, and
prints what Pieria must make of it (crafted.txt). A frame is written over the first packet of a
carrier file, a second of noise from Apple's encoder, padded with zeros to the packet's size;
the decoders' first samples are the frame's, unless they refuse it, when theirs start with the
carrier's second frame or with silence. Each line: the case, the cookie and the frame in hex,
and the FNV-1a 64 hash of the samples Pieria must decode (interleaved, each a 32-bit
little-endian integer shifted up to 32 bits), or "refused".

What each case expects is stated, and checked against the decoders: "both" where both decoders
give the same samples, and "refused" where at least one refuses the frame or they give different
samples, and Pieria refuses it (`docs/decisions/alac-decoder.md`). Needs ffmpeg and afconvert; standard library only.

    python3 crafted.py > crafted.txt
"""

import array
import json
import os
import random
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
N = 64


class Writer:
    def __init__(self):
        self.bits = []

    def put(self, v, n):
        self.bits.extend((v >> i) & 1 for i in range(n - 1, -1, -1))

    def bytes(self):
        b = self.bits + [0] * (-len(self.bits) % 8)
        return bytes(int("".join(map(str, b[i:i + 8])), 2) for i in range(0, len(b), 8))


def put_value(w, v, k, width):
    """A value as the entropy decoder reads it (docs/observations/alac-entropy.md)."""
    m = (1 << k) - 1
    q, r = divmod(v, m)
    if q >= 9:
        w.put(0x1FF, 9)
        w.put(v, width)
        return
    w.put((1 << q) - 1, q)
    w.put(0, 1)
    if r == 0:
        w.put(0, k - 1)
    else:
        w.put(r + 1, k)


def put_residuals(w, res, width, pb, mb, kb):
    history, modifier, i = mb, 0, 0
    while i < len(res):
        k = min(((history >> 9) + 3).bit_length() - 1, kb)
        e = res[i]
        folded = 2 * e if e >= 0 else -2 * e - 1
        put_value(w, folded - modifier, k, width)
        modifier = 0
        i += 1
        history = 0xFFFF if folded > 0xFFFF else history + folded * pb - ((history * pb) >> 9)
        if history < 128 and i < len(res):
            k = 32 - history.bit_length() + ((history + 16) >> 6) - 24
            zeros = 0
            while i + zeros < len(res) and res[i + zeros] == 0:
                zeros += 1
            put_value(w, zeros, k, 16)
            i += zeros
            modifier, history = 1, 0
            if i < len(res) and res[i] == 0:
                raise ValueError("a zero right after a run can't be coded")


def element(w, depth, residuals=None, *, tag=None, n=N, shift=0, escaped=None, mix=(0, 0),
            predictors=None, factor=4, low=None):
    """One element; `residuals` one list per channel, or `escaped` interleaved samples."""
    width = len(residuals) if residuals else 1 + (tag == 1)
    w.put(tag if tag is not None else width - 1, 3)
    w.put(0, 4 + 12)
    w.put(1, 1)
    w.put(shift, 2)
    w.put(int(escaped is not None), 1)
    w.put(n, 32)
    if escaped is not None:
        for s in escaped:
            w.put(s & ((1 << depth) - 1), depth)
        return
    w.put(mix[0], 8)
    w.put(mix[1] & 0xFF, 8)
    for c in range(width):
        mode, den, coefficients = (predictors or [(0, 9, [])] * width)[c]
        w.put(mode, 4)
        w.put(den, 4)
        w.put(factor, 3)
        w.put(len(coefficients), 5)
        for co in coefficients:
            w.put(co & 0xFFFF, 16)
    for i in range(n if shift else 0):
        for c in range(width):
            w.put(low[c][i], 8 * shift)
    for c in range(width):
        put_residuals(w, residuals[c], depth - 8 * shift + width - 1, 40 * factor // 4, 10, 14)


def frame(*elements):
    w = Writer()
    for e in elements:
        e(w)
    w.put(7, 3)
    return w.bytes()


def run(args):
    return subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout


CARRIERS = {}


def carrier(depth, channels, folder):
    """Apple's encoding of a second of noise, whose frames are as large as ALAC's get."""
    key = (depth, channels)
    if key not in CARRIERS:
        wav = os.path.join(folder, "carrier%d-%d.wav" % key)
        expr = "|".join("random(%d)*2-1" % c for c in range(channels))
        run(["ffmpeg", "-v", "quiet", "-y", "-f", "lavfi", "-i", "aevalsrc=%s:s=44100:d=1" % expr,
             "-c:a", "pcm_s%dle" % depth, wav])
        out = wav[:-4] + ".m4a"
        run(["afconvert", "-f", "m4af", "-d", "alac", wav, out])
        CARRIERS[key] = out
    return CARRIERS[key]


def decoders(path, channels, depth):
    """The first N samples per channel each decoder gives, as left-aligned 32-bit values."""
    out = path + ".wav"
    run(["afconvert", "-f", "WAVE", "-d", "LEI32", path, out])
    data = open(out, "rb").read() if os.path.exists(out) else b""
    found = {}
    for name, raw in (("ffmpeg", run(["ffmpeg", "-v", "quiet", "-i", path, "-f", "s32le", "-"])),
                      ("apple", data[data.find(b"data") + 8:] if data else b"")):
        pcm = array.array("i")
        pcm.frombytes(raw[:len(raw) // 4 * 4])
        found[name] = [list(pcm[c::channels][:N]) for c in range(channels)]
    return found


def place(path, out, data):
    packets = json.loads(run(["ffprobe", "-v", "quiet", "-show_packets", "-show_entries",
                              "packet=pos,size", "-of", "json", path]))["packets"]
    blob = bytearray(open(path, "rb").read())
    pos, size = int(packets[0]["pos"]), int(packets[0]["size"])
    if len(data) > size:
        sys.exit("a crafted frame larger than the carrier's packet")
    blob[pos:pos + size] = data + bytes(size - len(data))
    open(out, "wb").write(blob)
    cookie = blob.find(b"alac", blob.find(b"alac", blob.find(b"stsd")) + 4)
    return bytes(blob[cookie + 8:cookie + 32])


def fnv(channels):
    h = 0xCBF29CE484222325
    for samples in zip(*channels):
        for s in samples:
            for byte in (s & 0xFFFFFFFF).to_bytes(4, "little"):
                h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return "%016x" % h


def small(n, a):
    return [random.randint(-a, a) for _ in range(n)]


def cases():
    random.seed(9)
    s, t = small(N, 300), small(N, 300)
    c31 = [random.randint(-300, 300) for _ in range(31)]
    big = [(0, 12, [32000, -32000, 32000, -32000]), (0, 12, [32000, 32000, 32000, 32000])]
    pair = lambda **kw: (lambda w: element(w, 16, [s, t], **kw))
    single = lambda **kw: (lambda w: element(w, 16, [s], **kw))
    low = [[random.randint(0, 0xFFFFFF) for _ in range(N)] for _ in range(2)]
    escaped = [random.randint(-32768, 32767) for _ in range(2 * N)]
    yield "order-31-is-first-difference", 16, 1, "both", [single(predictors=[(0, 9, c31)])]
    yield "order-30", 16, 1, "both", [single(predictors=[(0, 9, c31[:30])])]
    yield "shift-0", 16, 1, "refused", [single(predictors=[(0, 0, [1])])]
    yield "history-factor-0", 16, 1, "refused", [lambda w: element(w, 16, [small(N, 2)], factor=0)]
    yield "history-factor-7", 16, 1, "both", [single(factor=7)]
    yield "low-frequency-tag", 16, 1, "both", [single(tag=3)]
    yield "tag-2", 16, 1, "refused", [single(tag=2)]
    yield "mode-1", 16, 1, "refused", [single(predictors=[(1, 9, [])])]
    yield "negative-mix", 16, 2, "refused", [pair(mix=(1, -1))]
    yield "mix-shift-31", 16, 2, "both", [pair(mix=(31, 100))]
    yield "mix-shift-32", 16, 2, "refused", [pair(mix=(32, 3))]
    yield "two-singles-for-a-pair", 16, 2, "both", [single(), lambda w: element(w, 16, [t])]
    yield "single-in-stereo", 16, 2, "refused", [single()]
    yield "lengths-differ", 16, 2, "refused", [single(), lambda w: element(w, 16, [t[:32]], n=32)]
    yield "empty", 16, 1, "refused", [lambda w: element(w, 16, [[]], n=0)]
    yield "longer-than-setup", 16, 1, "refused", [lambda w: element(w, 16, [[1] + [0] * 4096],
                                                                    n=4097)]
    yield "escaped-with-shift", 16, 2, "both", [lambda w: element(w, 16, tag=1, shift=1,
                                                                  escaped=escaped)]
    yield "wraps-at-32-bits", 24, 2, "both", [lambda w: element(w, 24, [small(N, 30), small(N, 30)],
                                                              predictors=big)]
    yield "low-bits-24", 32, 2, "refused", [lambda w: element(w, 32, [small(N, 50), small(N, 50)],
                                                              shift=3, low=low)]
    yield "pair-of-33-bits", 32, 2, "refused", [lambda w: element(w, 32, [s, t])]
    yield "mono-32-bits", 32, 1, "both", [lambda w: element(w, 32, [small(N, 2**30)])]
    edge = [(0, 15, [32767, -32768, 32767, -32768])]
    yield "coefficients-wrap-at-16-bits", 16, 1, "both", [single(predictors=edge)]
    # Escaped elements whose low bytes are set: pairs decode alike, single channels don't, and
    # ffmpeg's decoder refuses an escaped 32-bit pair without them.
    for depth, channels, shift, expect in ((16, 1, 1, "refused"), (24, 1, 1, "refused"),
                                           (32, 1, 2, "refused"), (16, 2, 2, "both"),
                                           (24, 2, 1, "both"), (24, 2, 2, "both"),
                                           (32, 2, 2, "both"), (32, 2, 0, "refused")):
        samples = [random.randint(-(1 << (depth - 1)), (1 << (depth - 1)) - 1)
                   for _ in range(channels * N)]
        yield ("escaped-%d-bits-%d-channels-low-bytes-%d" % (depth, channels, shift), depth,
               channels, expect,
               [lambda w, d=depth, c=channels, sh=shift, e=samples:
                element(w, d, tag=c - 1, shift=sh, escaped=e)])


def main():
    with tempfile.TemporaryDirectory() as folder:
        for name, depth, channels, expect, elements in cases():
            data = frame(*elements)
            path = os.path.join(folder, name + ".m4a")
            car = carrier(depth, channels, folder)
            cookie = place(car, path, data)
            seen = decoders(path, channels, depth)
            second = decoders_after(car, channels)
            verdict = {k: classify(v, second) for k, v in seen.items()}
            check(name, expect, verdict)
            result = fnv(seen["apple"]) if expect != "refused" else "refused"
            print(name, cookie.hex(), data.hex(), result)


def decoders_after(path, channels):
    """The carrier's samples from its second frame on, as ffmpeg decodes it."""
    raw = run(["ffmpeg", "-v", "quiet", "-i", path, "-f", "s32le", "-"])
    pcm = array.array("i")
    pcm.frombytes(raw[:len(raw) // 4 * 4])
    return [list(pcm[c::channels][4096:4096 + N]) for c in range(channels)]


def classify(samples, second):
    if samples == second or not samples[0] or not any(any(c) for c in samples):
        return "refused"
    return fnv(samples)


def check(name, expect, verdict):
    ff, ap = verdict["ffmpeg"], verdict["apple"]
    ok = {
        "both": ff == ap != "refused",
        "refused": "refused" in (ff, ap) or ff != ap,
    }[expect]
    if not ok:
        sys.exit("%s: expected %s, ffmpeg %s, Apple %s" % (name, expect, ff, ap))


if __name__ == "__main__":
    main()
