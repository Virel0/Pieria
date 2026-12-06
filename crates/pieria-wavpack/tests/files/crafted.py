"""Crafts WavPack blocks the encoder doesn't write, has ffmpeg's decoder decode each, and prints
what Pieria must make of it (crafted.txt): the case, the block in hex, and either the FNV-1a 64
hash of the samples (interleaved, 4 little-endian bytes each: integers shifted up to 32 bits,
floats as they are) or "refused". A block's checksums are filled in from ffmpeg's first decode
of it, which ignores them, and the block decoded again to check them.

Each case says what it expects, checked against the decoder: "decoded" where ffmpeg's decoder
decodes the block without complaint; "refused" where it refuses the block, or decodes it in a
way the observations explain nothing of (`docs/decisions/wavpack-decoder.md`). Needs ffmpeg;
standard library only.

    python3 crafted.py > crafted.txt
"""

import os
import random
import struct
import subprocess
import tempfile

LOG = 0x0B00  # medians of 1024, high enough that no run of zeros starts


class Writer:
    """Bits, lowest first."""

    def __init__(self):
        self.bits = []

    def put(self, v, n):
        self.bits.extend((v >> k) & 1 for k in range(n))

    def bytes(self):
        b = self.bits + [0] * (-len(self.bits) % 16)
        return bytes(sum(b[i + k] << k for k in range(8)) for i in range(0, len(b), 8))


def put_number(w, n):
    """A number as the escape and zero runs read it: its length in ones, a zero, its bits."""
    if n < 2:
        w.put((1 << n) - 1, n)
        w.put(0, 1)
        return
    length = n.bit_length()
    w.put((1 << length) - 1, length)
    w.put(0, 1)
    w.put(n & ((1 << (length - 1)) - 1), length - 1)


def ones_for(m, mag):
    """The count of ones and the range the decoder will choose, moving the medians as it does
    (docs/observations/wavpack-entropy.md)."""
    def step(x):
        return (x >> 4) + 1
    if mag < step(m[0]):
        hi = step(m[0]) - 1
        m[0] -= ((m[0] + 126) // 128) * 2
        return 0, 0, hi
    lo = step(m[0])
    m[0] += ((m[0] + 128) // 128) * 5
    if mag < lo + step(m[1]):
        hi = lo + step(m[1]) - 1
        m[1] -= ((m[1] + 62) // 64) * 2
        return 1, lo, hi
    lo += step(m[1])
    m[1] += ((m[1] + 64) // 64) * 5
    if mag < lo + step(m[2]):
        hi = lo + step(m[2]) - 1
        m[2] -= ((m[2] + 30) // 32) * 2
        return 2, lo, hi
    k = (mag - lo) // step(m[2])
    lo += k * step(m[2])
    hi = lo + step(m[2]) - 1
    m[2] += ((m[2] + 32) // 32) * 5
    return 2 + k, lo, hi


def put_code(w, code, most):
    if most < 2:
        if most:
            w.put(code, 1)
        return
    width = most.bit_length()
    extras = (1 << width) - most - 1
    if code < extras:
        w.put(code, width - 1)
    else:
        w.put((code + extras) >> 1, width - 1)
        w.put((code + extras) & 1, 1)


def words(values, channels):
    """Interleaved residuals, coded with medians of 1024 that stay above 2."""
    medians = [[1024] * 3 for _ in range(channels)]
    plan = []
    for k, v in enumerate(values):
        mag = v if v >= 0 else ~v
        plan.append(ones_for(medians[k % channels], mag) + (mag, v < 0))
        if medians[k % channels][0] < 2:
            raise ValueError("medians fell below 2")
    w = Writer()
    holding_one = holding_zero = 0
    for k, (ones, lo, hi, mag, negative) in enumerate(plan):
        following = 1 if k + 1 < len(plan) and plan[k + 1][0] > 0 else 0
        if holding_zero:
            holding_zero = 0
        else:
            count = 2 * (ones - holding_one) + following
            if count >= 16:
                w.put(0xFFFF, 16)
                w.put(0, 1)
                put_number(w, count - 16)
            else:
                w.put((1 << count) - 1, count)
                w.put(0, 1)
            holding_one, holding_zero = following, 1 - following
        put_code(w, mag - lo, hi - lo)
        w.put(1 if negative else 0, 1)
    return w.bytes()


def sub(id_, data):
    odd = len(data) & 1
    data += b"\0" * odd
    words_ = len(data) // 2
    if words_ > 255:
        head = bytes([id_ | 0x80 | 0x40 * odd, words_ & 0xFF, words_ >> 8 & 0xFF, words_ >> 16])
    else:
        head = bytes([id_ | 0x40 * odd, words_])
    return head + data


def block(n, flags, subs, crc, version=0x410):
    body = b"".join(subs)
    return b"wvpk" + struct.pack("<IHBBIIIII", 24 + len(body), version, 0, 0, n, 0, n, flags,
                                 crc) + body


def flags_for(bytes_per_sample, channels, extra=0, shift=0):
    f = (bytes_per_sample - 1) | (4 if channels == 1 else 0) | (bytes_per_sample * 8 - 1) << 18
    return f | 10 << 23 | 3 << 11 | shift << 13 | extra  # 48 kHz, initial and final


def crc_int(values):
    c = 0xFFFFFFFF
    for v in values:
        c = (c * 3 + v) & 0xFFFFFFFF
    return c


def crc_wvx_int(values):
    c = 0xFFFFFFFF
    for v in values:
        v &= 0xFFFFFFFF
        c = (c * 9 + (v & 0xFFFF) * 3 + (v >> 16)) & 0xFFFFFFFF
    return c


def crc_wvx_float(bits):
    c = 0xFFFFFFFF
    for b in bits:
        c = (c * 27 + (b & 0x7FFFFF) * 9 + (b >> 23 & 0xFF) * 3 + (b >> 31)) & 0xFFFFFFFF
    return c


def ffmpeg(data, folder, kind):
    path = os.path.join(folder, "case.wv")
    open(path, "wb").write(data)
    out = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-f",
                          "f32le" if kind == "float" else "s32le", "-"], capture_output=True)
    return out.stdout, out.stderr.decode().strip()


def fnv(data):
    h = 0xCBF29CE484222325
    for byte in data:
        h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return "%016x" % h


def case(values, channels=1, bps=4, terms=None, weights=None, samples=b"", extra=(),
         flags=0, shift=0, wvx=None, version=0x410, entropy=None):
    """A block's parts, its checksums to be filled in: `values` the interleaved residuals; one
    pass of term 1 at weight 0 unless `terms` says otherwise."""
    terms = bytes([6]) if terms is None else terms
    weights = bytes(len(terms) * channels) if weights is None else weights
    entropy = struct.pack("<hhh", LOG, LOG, LOG) * channels if entropy is None else entropy
    stream = words(values, channels) if entropy != bytes(6 * channels) else values
    return dict(values=values, channels=channels, bps=bps, terms=terms, weights=weights,
                samples=samples, entropy=entropy, stream=stream, extra=list(extra), flags=flags,
                shift=shift, wvx=wvx, version=version)


def build(c, crc, wvx_crc):
    subs = [sub(2, c["terms"]), sub(3, c["weights"]), sub(4, c["samples"]),
            sub(5, c["entropy"])] + c["extra"] + [sub(0xA, c["stream"])]
    if c["wvx"] is not None:
        subs.append(sub(0xC, struct.pack("<I", wvx_crc) + c["wvx"]))
    n = c.get("n") or len(c["values"]) // c["channels"]
    return block(n, flags_for(c["bps"], c["channels"], c["flags"], c["shift"]), subs, crc,
                 c["version"])


def logs(values):
    return b"".join(struct.pack("<h", v) for v in values)


def random_bits(n):
    w = Writer()
    w.put(random.getrandbits(n), n)
    return w.bytes()


def cases():
    random.seed(21)
    v = [random.randint(-20000, 20000) for _ in range(48)]
    stereo = [random.randint(-3000, 3000) for _ in range(2 * 48)]
    # The exponent table, 16 entries a block through term 8's samples, weight 1.0, residuals 0
    # (a run of zeros).
    for k in range(16):
        zero = Writer()
        put_number(zero, 16)
        c = case([], 2, terms=bytes([8 + 5]), weights=bytes([127, 127]),
                 samples=logs([0x900 | (16 * k + j) for j in range(16)]), entropy=bytes(12))
        c.update(stream=zero.bytes(), n=8)
        yield "exponent-table-%02d" % k, "int", "decoded", c
    zero = Writer()
    put_number(zero, 8)
    c = case([], 1, terms=bytes([13]), weights=bytes([127]), entropy=bytes(6),
             samples=logs([0x1E00, 0x1FFF, 0x2000, 0x2100, 0x7FFF, -0x1FFF, -0x2000, -0x8000]))
    c.update(stream=zero.bytes(), n=8)
    yield "exponent-past-32-bits", "int", "decoded", c
    for f in (0x01, 0x02, 0x04, 0x05, 0x06, 0x08, 0x10, 0x18, 0x12):
        values = [x % 5000 - 2500 for x in v] + [0, 0, 0x1000000, -0x1000000]
        yield "float-flags-%02x" % f, "float", "decoded", case(
            values, flags=0x80, extra=[sub(8, bytes([f, 0, 126, 127]))], wvx=random_bits(3000))
    yield "float-shift", "float", "decoded", case(
        v, flags=0x80, extra=[sub(8, bytes([0, 3, 140, 127]))])
    for info in ((0, 4, 0, 0), (0, 0, 3, 0), (0, 0, 0, 2)):
        yield "int32-%d-%d-%d" % info[1:], "int", "decoded", case(v, extra=[sub(9, bytes(info))])
    for info in ((0, 2, 3, 0), (0, 2, 0, 2), (0, 0, 3, 2)):
        yield "int32-%d-%d-%d" % info[1:], "int", "refused", case(v, extra=[sub(9, bytes(info))])
    yield "int32-sent-8", "int", "decoded", case(
        [x // 512 for x in v], extra=[sub(9, bytes([8, 0, 0, 0]))], wvx=random_bits(400))
    for terms in ([-1], [-2], [-3], [-3, -1, 2, 17]):
        for delta in (1, 7):
            tb = bytes([(t + 5) & 0x1F | delta << 5 for t in terms])
            wb = bytes(random.choice([127, 126, 0x81, 100, 0]) for _ in range(2 * len(terms)))
            name = "terms-%s-delta-%d" % ("_".join(str(t) for t in terms), delta)
            yield name, "int", "decoded", case(stereo, 2, terms=tb, weights=wb,
                                               samples=logs([0xA00, -0x980]))
    for t in (-4, 0, 9, 16, 19):
        yield "term-%d" % t, "int", "refused", case(v, terms=bytes([(t + 5) & 0x1F]),
                                                    weights=bytes([64]))
    yield "mono-term--1", "int", "refused", case(v, terms=bytes([4]), weights=bytes([64]))
    yield "seventeen-passes", "int", "refused", case(v, terms=bytes([6] * 17))
    yield "sixteen-passes", "int", "decoded", case(v, terms=bytes([6] * 16))
    yield "hybrid", "int", "refused", case(v, flags=0x8)
    yield "dsd", "int", "refused", case(v, flags=1 << 31)
    yield "no-passes", "int", "refused", case(v, terms=b"")
    zero = Writer()
    put_number(zero, 48)
    c = case([], 1, terms=b"", entropy=bytes(6))
    c.update(stream=zero.bytes(), n=48)
    yield "no-passes-silent", "int", "decoded", c
    yield "shift-3", "int", "decoded", case(v, shift=3)
    # Counts of ones past 16: only exactly 16 is followed by a number; a count stops at 33. A
    # number 32 bits long makes ffmpeg's decoder give the block as silence.
    tail = [random.getrandbits(1) for _ in range(400)]
    for ones, length in ((17, None), (25, None), (40, None), (16, 31), (16, 32)):
        w = Writer()
        w.put((1 << ones) - 1, ones)
        w.put(0, 1)
        if length:
            w.put((1 << length) - 1, length)
            w.put(0, 1)
        for bit in tail:
            w.put(bit, 1)
        c = case([])
        c.update(stream=w.bytes(), n=8)
        name = "ones-%d" % ones + ("-number-%d-bits" % length if length else "")
        yield name, "int", "refused" if length == 32 else "decoded", c
    for bps, big in ((1, [200, -200, 127, -128, 300, 5]), (2, [40000, -40000, 32767, -32768, 70000, 5]),
                     (3, [9000000, -9000000, 8388607, 5])):
        yield "wraps-%d-bits" % (8 * bps), "int", "decoded", case(big * 4, bps=bps)
    yield "version-402", "int", "decoded", case(v, version=0x402)


def main():
    with tempfile.TemporaryDirectory() as folder:
        for name, kind, expect, c in cases():
            first, err = ffmpeg(build(c, 0, 0), folder, kind)
            if expect == "refused":
                print(name, build(c, 0, 0).hex(), "refused")
                continue
            if err or not first:
                raise SystemExit("%s: ffmpeg refused it: %s" % (name, err))
            out = list(struct.unpack("<%dI" % (len(first) // 4), first))
            signed = [x - (1 << 32) if x >> 31 else x for x in out]
            if kind == "float" or c["extra"]:
                crc = crc_int(c["values"])
            else:
                # The checksum is of the samples before the shift and before wrapping.
                width = 8 * c["bps"]
                crc = crc_int([s >> (32 - width) >> c["shift"] for s in signed])
                if c["bps"] < 4 or c["shift"]:
                    crc = crc_int(c["values"])
            wvx_crc = crc_wvx_float(out) if kind == "float" else crc_wvx_int(signed)
            data = build(c, crc, wvx_crc)
            again, err = ffmpeg(data, folder, kind)
            if again != first:
                raise SystemExit("%s: decoded differently with its checksums" % name)
            print(name, data.hex(), fnv(first))


if __name__ == "__main__":
    main()
