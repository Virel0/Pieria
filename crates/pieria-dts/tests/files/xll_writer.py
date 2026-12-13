"""Writes DTS-HD extension substreams carrying lossless (XLL) frames, as ETSI TS 102 114 v1.6.1
lays them out (7.5 and clause 8), for the crate's tests: no encoder for the format is freely
available, so the test streams are written here, from PCM chosen for each test, with the
parameters each test names. Standard library only.

`encode` turns PCM into the residuals a frame carries, given its prediction and decorrelation
parameters; `xll_frame` packs them; `substream` wraps a frame in an extension substream, after
a core frame or alone. Where the specification leaves a detail open, the writer does what
ffmpeg's decoder reads (`docs/observations/dts-lossless.md`).
"""

# 8.5.4's TABLE{}: reflection coefficients times 2^16 by quantized log-area ratio index.
REFLECTION = [
    0, 3070, 5110, 7140, 9156, 11154, 13132, 15085, 17010, 18904, 20764, 22588, 24373, 26117,
    27818, 29474, 31085, 32648, 34164, 35631, 37049, 38418, 39738, 41008, 42230, 43404, 44530,
    45609, 46642, 47630, 48575, 49477, 50337, 51157, 51937, 52681, 53387, 54059, 54697, 55302,
    55876, 56421, 56937, 57426, 57888, 58326, 58741, 59132, 59502, 59852, 60182, 60494, 60789,
    61066, 61328, 61576, 61809, 62029, 62236, 62431, 62615, 62788, 62951, 63105, 63250, 63386,
    63514, 63635, 63749, 63855, 63956, 64051, 64140, 64224, 64302, 64376, 64446, 64512, 64573,
    64631, 64686, 64737, 64785, 64830, 64873, 64913, 64950, 64986, 65019, 65050, 65079, 65107,
    65133, 65157, 65180, 65202, 65222, 65241, 65259, 65275, 65291, 65306, 65320, 65333, 65345,
    65357, 65368, 65378, 65387, 65396, 65405, 65413, 65420, 65427, 65434, 65440, 65446, 65451,
    65456, 65461, 65466, 65470, 65474, 65478, 65481, 65485, 65488, 65491,
]


class Bits:
    """Bits written most significant first."""

    def __init__(self):
        self.bits = []

    def put(self, value, n):
        assert 0 <= value < (1 << n) or n == 0, (value, n)
        self.bits.extend((value >> i) & 1 for i in range(n - 1, -1, -1))

    def align(self):
        self.bits.extend([0] * (-len(self.bits) % 8))

    def bytes(self):
        self.align()
        return bytes(int("".join(map(str, self.bits[i:i + 8])), 2)
                     for i in range(0, len(self.bits), 8))


def crc16(data, crc=0xFFFF):
    """Annex B's CRC: x^16 + x^12 + x^5 + 1 from 0xFFFF."""
    for b in data:
        crc ^= b << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def fold(x):
    return 2 * x if x >= 0 else -2 * x - 1


def width(values):
    return max((fold(v) for v in values), default=0).bit_length()


def lpc(indexes):
    """8.5.4's linear prediction coefficients from reflection coefficient indexes."""
    c = []
    for order, q in enumerate(indexes):
        rc = REFLECTION[q] if q >= 0 else -REFLECTION[-q]
        c = [c[m] + ((rc * c[order - 1 - m] + (1 << 15)) >> 16) for m in range(order)] + [rc]
    return c


def encode(cs, pcm):
    """The residuals, by coded channel, that decode to `pcm` (by original channel, one frame)
    under the set's prediction and pairwise decorrelation parameters."""
    n = cs["nch"]
    pw = cs.get("pw")
    coded = [list(pcm[pw["order"][k]] if pw else pcm[k]) for k in range(n)]
    if pw:
        for p, c in enumerate(pw["coeffs"]):
            if c:
                coded[2 * p + 1] = [j - ((c * b + 4) >> 3)
                                    for b, j in zip(coded[2 * p], coded[2 * p + 1])]
    adaptive = cs.get("adapt", [0] * n)
    fixed = cs.get("fixed", [0] * n)
    out = []
    for k in range(n):
        s = coded[k]
        if adaptive[k]:
            p, c = adaptive[k], lpc(cs["refl"][k])
            e = list(s[:p])
            for i in range(p, len(s)):
                acc = sum(c[j] * s[i - 1 - j] for j in range(p))
                e.append(s[i] + max(-(1 << 23), min((1 << 23) - 1, (acc + (1 << 15)) >> 16)))
        else:
            e = list(s)
            for _ in range(fixed[k]):
                e = [e[0]] + [e[i] - e[i - 1] for i in range(1, len(e))]
        out.append(e)
    return out


def abit_bits(cs, sets):
    n = 5 if cs["bits"] > 16 else 4 if cs["bits"] > 8 else 3
    return n + 1 if sets > 1 and n < 5 else n


def set_header(cs, mask_bits, size_bits):
    """A channel set's sub-header (table 8-4)."""
    w = Bits()
    w.put(0, 10)
    n = cs["nch"]
    w.put(n - 1, 4)
    w.put(cs.get("original", (1 << n) - 1), n)
    w.put(cs.get("resolution", cs["bits"]) - 1, 5)
    w.put(cs["bits"] - 1, 5)
    w.put(cs.get("rate", 12), 4)
    w.put(0, 4)
    w.put(cs.get("primary", 1), 1)
    dm = cs.get("dmix")
    w.put(1 if dm else 0, 1)
    if dm:
        w.put(dm["embedded"], 1)
        if cs.get("primary", 1):
            w.put(dm["type"], 3)
    w.put(cs.get("hier", 1), 1)
    for c in dm["codes"] if dm else []:
        w.put(c, 9)
    w.put(1, 1)
    w.put(cs["mask"], mask_bits)
    pw = cs.get("pw")
    w.put(1 if pw else 0, 1)
    if pw:
        for o in pw["order"]:
            w.put(o, (n - 1).bit_length())
        for c in pw["coeffs"]:
            w.put(1 if c else 0, 1)
            if c:
                w.put(fold(c), 7)
    adaptive = cs.get("adapt", [0] * n)
    for a in adaptive:
        w.put(a, 4)
    for a, f in zip(adaptive, cs.get("fixed", [0] * n)):
        if a == 0:
            w.put(f, 2)
    for indexes in cs.get("refl", [[]] * n):
        for q in indexes:
            w.put(fold(q), 8)
    if "lsb" in cs:
        widths, adjust = cs["lsb"]
        w.put(cs["lsb_size"], size_bits)
        for x in widths + adjust:
            w.put(x, 4)
    body = bytearray(w.bytes())
    size = len(body) + 2
    body[0] = (size - 1) >> 2
    body[1] = (body[1] & 0x3F) | (((size - 1) & 3) << 6)
    return bytes(body) + crc16(body).to_bytes(2, "big")


def rice_parameter(values):
    """A Rice parameter that suits `values`: about the width of their mean folded size."""
    if not values:
        return 0
    return max(0, (sum(fold(v) for v in values) // len(values)).bit_length() - 1)


def resolve(code, head, rest):
    """A Rice or hybrid code with its parameters chosen from the data where given as None."""
    if code[0] == "linear":
        return code
    k = rice_parameter(rest) if code[1] is None else code[1]
    k0 = rice_parameter(head) if code[2] is None else code[2]
    return (code[0], k, k0) + tuple(code[3:])


def rice(w, u, k):
    w.bits.extend([0] * (u >> k) + [1])
    if k:
        w.put(u & ((1 << k) - 1), k)


def segment(cs, sets, samples, seg, abits, lsbs, crcs=0):
    """One channel set's data in one segment (8.5.2): parameters, entropy codes, LSB part."""
    w = Bits()
    n = cs["nch"]
    common = cs.get("common", False)
    reuse = seg != 0 and cs.get("reuse", False)
    if seg != 0:
        w.put(1 if reuse else 0, 1)
    adaptive = cs.get("adapt", [0] * n)
    part1 = [max(adaptive) if common else a for a in adaptive]
    codes = [resolve(c, samples[p][:part1[p]], samples[p][part1[p]:])
             for p, c in enumerate(cs.get("code", [("linear",)] * n))]
    nb = abit_bits(cs, sets)
    if not reuse:
        w.put(1 if common else 0, 1)
        for c in codes[:1 if common else n]:
            w.put(0 if c[0] == "linear" else 1, 1)
            if c[0] != "linear" and not common:
                w.put(1 if c[0] == "hybrid" else 0, 1)
                if c[0] == "hybrid":
                    w.put(c[3] - 1, nb)
        for p, c in enumerate(codes[:1 if common else n]):
            a0, a = abits[p] if c[0] == "linear" else (c[2], c[1])
            linear = c[0] == "linear"
            if seg == 0:
                w.put(a0 - 1 if linear and a0 else a0, nb)
            w.put(a - 1 if linear and a else a, nb)
    for ch in range(n):
        p = 0 if common else ch
        c = codes[p]
        a0, a = abits[p] if c[0] == "linear" else (c[2], c[1])
        # A segment that reuses segment 0's parameters starts with part 1 too.
        first = part1[ch] if seg == 0 or reuse else 0
        head, rest = samples[ch][:first], samples[ch][first:]
        if c[0] == "linear":
            for bits, values in ((a0, head), (a, rest)):
                for v in values if bits else []:
                    w.put(fold(v), bits)
            continue
        for v in head:
            rice(w, fold(v), a0)
        isolated = set()
        if c[0] == "hybrid":
            loci = (len(samples[ch]) - 1).bit_length()
            isolated = [i for i, v in enumerate(rest) if fold(v) >> a > 16][:(1 << loci) - 1]
            w.put(len(isolated), loci)
            for i in isolated:
                w.put(i, loci)
        for i, v in enumerate(rest):
            if i in isolated:
                w.put(fold(v), c[3])
            else:
                rice(w, fold(v), a)
    data = w.bytes()
    # Band CRCs (table 8-2): after the MSB part, and after the LSB part from mode 2 on.
    if crcs >= 1:
        data += crc16(data).to_bytes(2, "big")
    if lsbs is None:
        return data
    l = Bits()
    for ch, values in enumerate(lsbs):
        for v in values:
            if cs["lsb"][0][ch]:
                l.put(v, cs["lsb"][0][ch])
    low = l.bytes()
    if crcs >= 2 and low:
        low += crc16(low).to_bytes(2, "big")
    return data + low


def linear_abits(cs, residuals, segments, length):
    """Each parameter set's binary code widths for part 1 and the rest, wide enough for every
    segment (as reused parameters must be)."""
    n = cs["nch"]
    common = cs.get("common", False)
    adaptive = cs.get("adapt", [0] * n)
    out = []
    for p in range(1 if common else n):
        chans = range(n) if common else [p]
        first = max(adaptive) if common else adaptive[p]
        head = [v for c in chans for s in range(segments)
                for v in residuals[c][s * length:s * length + first]]
        rest = [v for c in chans for s in range(segments)
                for v in residuals[c][s * length + first:(s + 1) * length]]
        out.append(tuple(max(width(x), 2) if width(x) else 0 for x in (head, rest)))
    return out


def xll_frame(sets, residuals, segments=2, length=256, lsbs=None, mask_bits=11, crcs=0,
              fixed_lsb=0):
    """A lossless frame (8.3): `residuals` per set and coded channel, `lsbs` per set and
    channel where the sets split samples into MSB and LSB parts (each set names `lsb`), with
    band CRCs by `nBandDataCRCEn` (`crcs`) and the LSB part's fixed width if any."""
    split = lsbs is not None
    for cs in sets:
        if split:
            cs["lsb_size"] = (sum(cs["lsb"][0]) * length + 7) // 8
    abits = [linear_abits(cs, r, segments, length) for cs, r in zip(sets, residuals)]
    data = [[segment(cs, len(sets), [c[s * length:(s + 1) * length] for c in r], s, ab,
                     [c[s * length:(s + 1) * length] for c in lsbs[k]] if split else None,
                     crcs)
             for k, (cs, r, ab) in enumerate(zip(sets, residuals, abits))]
            for s in range(segments)]
    sizes = [len(x) for row in data for x in row]
    size_bits = max(max(sizes) - 1, max(cs.get("lsb_size", 0) for cs in sets), 1).bit_length()
    heads = b"".join(set_header(cs, mask_bits, size_bits) for cs in sets)
    navi = Bits()
    for size in sizes:
        navi.put(size - 1, size_bits)
    navi = navi.bytes()
    body = heads + navi + crc16(navi).to_bytes(2, "big") + b"".join(x for r in data for x in r)
    for frame_bits in range(8, 33):
        rest = Bits()
        for v, n in ((len(sets) - 1, 4), (segments.bit_length() - 1, 4),
                     (length.bit_length() - 1, 4), (size_bits - 1, 5), (crcs, 2),
                     (1 if split else 0, 1), (mask_bits - 1, 5)):
            rest.put(v, n)
        if split:
            rest.put(fixed_lsb, 4)
        header_size = (49 + frame_bits + len(rest.bits) + 7) // 8 + 2
        total = header_size + len(body)
        total += -total % 4
        if total - 1 < 1 << frame_bits:
            break
    h = Bits()
    for v, n in ((0x41A29547, 32), (0, 4), (header_size - 1, 8), (frame_bits - 1, 5),
                 (total - 1, frame_bits)):
        h.put(v, n)
    h.bits.extend(rest.bits)
    head = h.bytes()
    head += crc16(head[4:]).to_bytes(2, "big")
    frame = head + body
    return frame + bytes(total - len(frame))


def substream(xll, channels, bits, speakers, core):
    """An extension substream (table 7-2) with one asset holding `xll` (tables 7-5 to 7-7):
    after a core frame (coding mode 0, the core substream's core with XLL) or alone (coding
    mode 1), its XLL frame starting at the asset's XLL data."""
    a = Bits()
    for v, n in ((0, 9), (0, 3), (0, 3), (bits - 1, 5), (12, 4), (channels - 1, 8), (1, 1)):
        a.put(v, n)
    a.bits.extend([0] * ((channels > 2) + (channels > 6)))
    for v, n in ((1, 1), (3, 2), (speakers, 16), (0, 3), (0, 2)):
        a.put(v, n)
    if core:
        a.put(0, 2)
        a.put(0x201, 12)
    else:
        a.put(1, 2)
    # The XLL size, a sync word at its start without delay, and the stream ID.
    for v, n in ((len(xll) - 1, 16), (1, 1), (0, 4), (0, 5), (0, 1), (0, 16), (0, 3), (0, 2)):
        a.put(v, n)
    asset = bytearray(a.bytes())
    asset[0] = (len(asset) - 1) >> 1
    asset[1] = (asset[1] & 0x7F) | (((len(asset) - 1) & 1) << 7)

    def header(size):
        h = Bits()
        for v, n in ((0x64582025, 32), (0, 8), (0, 2), (0, 1), (size - 1, 8),
                     (size + len(xll) - 1, 16), (1, 1), (0, 2), (0, 3), (0, 1), (0, 3), (0, 3),
                     (1, 1), (1, 8), (0, 1), (len(xll) - 1, 16)):
            h.put(v, n)
        for b in asset:
            h.put(b, 8)
        h.put(1 if core else 0, 1)
        if core:
            h.put(0, 5)
        h.align()
        return h

    head = header(len(header(1).bits) // 8 + 2).bytes()
    return head + crc16(head[5:]).to_bytes(2, "big") + xll
