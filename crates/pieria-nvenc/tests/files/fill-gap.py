# Usage: fill-gap.py IN OUT: writes the H.264 Annex B stream IN with a picture for each frame_num
# left out, a P picture with every macroblock skipped, which repeats the picture before it. For
# streams like `pieria-vaapi`'s h264-gaps-176x144: 99 macroblocks a picture, one slice each, no B
# pictures, frame_num in 4 bits and pictures in order (pic_order_cnt_type 2).
import re
import sys

data = open(sys.argv[1], "rb").read()
units = [u for u in re.split(b"\x00\x00\x00?\x01", data) if u]


def ue(value):
    code = f"{value + 1:b}"
    return "0" * (len(code) - 1) + code


def nal(header, bits):
    """A NAL unit with its trailing bits. None made here needs emulation prevention."""
    bits += "1"
    bits += "0" * (-len(bits) % 8)
    body = int(bits, 2).to_bytes(len(bits) // 8, "big")
    assert not re.search(b"\x00\x00[\x00-\x03]", body)
    return bytes([header]) + body


def frame_num(unit):
    bits, at = "".join(f"{b:08b}" for b in unit[1:12]), 0
    for _ in range(3):  # first_mb_in_slice, slice_type, pic_parameter_set_id
        zeros = bits.index("1", at) - at
        at += 2 * zeros + 1
    return int(bits[at : at + 4], 2)


# Picture parameter set 1: CAVLC, one reference, no weights, the deblocking filter's control.
pps = nal(0x68, ue(1) + ue(0) + "00" + ue(0) * 3 + "000" + ue(0) * 3 + "100")
out, last = [], None
for unit in units:
    if unit[0] & 31 in (1, 5):
        if last is None:
            out.append(pps)
        number = frame_num(unit)
        for missing in range(number if last is None else last + 1, number):
            # P, its frame_num, no lists or marking of its own, no quantizer change, no filter, and
            # a run of skipped macroblocks.
            header = ue(0) + ue(5) + ue(1) + f"{missing:04b}" + "000" + ue(0) + ue(1)
            out.append(nal(0x61, header + ue(99)))
        last = number
    out.append(unit)
open(sys.argv[2], "wb").write(b"".join(b"\x00\x00\x00\x01" + unit for unit in out))
