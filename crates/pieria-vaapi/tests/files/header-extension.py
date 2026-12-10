# Usage: header-extension.py IN OUT TRACE: copies the H.265 Annex B stream IN to OUT with a slice
# segment header extension of four zero bytes in every slice segment header, and the picture
# parameter sets' slice_segment_header_extension_present_flag set, so each header holds the
# emulation prevention byte the zeros need. TRACE is ffmpeg's trace_headers output for IN, which
# gives the bit positions of that flag and of each header's byte alignment. The pictures don't
# change: decoders pass over the extension's bytes.
import re
import sys

src, dst, trace = sys.argv[1], sys.argv[2], sys.argv[3]
flag_at = None
alignments = []
for line in open(trace):
    m = re.search(r"\] (\d+)\s+(\w+)", line)
    if not m:
        continue
    at, name = int(m.group(1)), m.group(2)
    if name == "slice_segment_header_extension_present_flag" and flag_at is None:
        flag_at = at
    elif name == "alignment_bit_equal_to_one":
        alignments.append(at)

data = open(src, "rb").read()
starts = [m.end() for m in re.finditer(b"\x00\x00\x01", data)]
units = [data[s:e].rstrip(b"\x00") for s, e in zip(starts, starts[1:] + [len(data)])]


def unescape(nal):
    out, zeros = bytearray(), 0
    for b in nal:
        if zeros >= 2 and b == 3:
            zeros = 0
            continue
        out.append(b)
        zeros = zeros + 1 if b == 0 else 0
    return out


def escape(rbsp):
    out, zeros = bytearray(), 0
    for b in rbsp:
        if zeros >= 2 and b <= 3:
            out.append(3)
            zeros = 0
        out.append(b)
        zeros = zeros + 1 if b == 0 else 0
    return bytes(out)


def bits(raw):
    return "".join(f"{b:08b}" for b in raw)


def pack(text):
    return bytes(int(text[i:i + 8], 2) for i in range(0, len(text), 8))


out = bytearray()
for nal in units:
    rbsp = unescape(nal)
    kind = (rbsp[0] >> 1) & 0x3F
    b = bits(rbsp)
    if kind == 34:
        b = b[:flag_at] + "1" + b[flag_at + 1:]
    elif kind < 32:
        at = alignments.pop(0)
        data_start = (at // 8 + 1) * 8
        extension = "00101" + "0" * 32  # ue(v) 4, then four zero bytes
        head = b[:at] + extension + "1"
        head += "0" * (-len(head) % 8)
        b = head + b[data_start:]
    out += b"\x00\x00\x00\x01" + escape(pack(b))
open(dst, "wb").write(out)
