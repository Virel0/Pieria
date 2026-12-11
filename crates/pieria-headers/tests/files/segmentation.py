#!/usr/bin/env python3
"""Rewrites the parameter sets of an x265 Annex B stream, as encoders that x265 isn't may write
them, so ffmpeg's configuration record for them can be observed: the sequence parameter set's
VUI gains a bitstream restriction with a given min_spatial_segmentation_idc, and, if asked, the
picture parameter set gains tiles. Every other unit is copied as it is. Fields are laid out as
ITU-T H.265 sections 7.3.2.3.1 and E.2.1 give them.

    segmentation.py IN.hevc OUT.hevc MIN_SPATIAL_SEGMENTATION [COLUMNS ROWS]

Standard library only. x265's sequence parameter set must end its VUI with
bitstream_restriction_flag and then sps_extension_present_flag both 0, and its picture parameter
set must have tiles off: the script stops otherwise.
"""

import re
import sys


def units(data):
    """The NAL units of an Annex B stream, trailing zero bytes left out."""
    starts = [m.end() for m in re.finditer(b'\x00\x00\x01', data)]
    found = []
    for i, start in enumerate(starts):
        end = starts[i + 1] - 3 if i + 1 < len(starts) else len(data)
        found.append(data[start:end].rstrip(b'\x00'))
    return found


def unescape(data):
    """The RBSP: emulation prevention bytes taken out."""
    out, zeros = bytearray(), 0
    for byte in data:
        if zeros >= 2 and byte == 3:
            zeros = 0
            continue
        out.append(byte)
        zeros = zeros + 1 if byte == 0 else 0
    return bytes(out)


def escape(data):
    """Emulation prevention bytes put back."""
    out, zeros = bytearray(), 0
    for byte in data:
        if zeros >= 2 and byte <= 3:
            out.append(3)
            zeros = 0
        out.append(byte)
        zeros = zeros + 1 if byte == 0 else 0
    return bytes(out)


def body_bits(unit):
    """A unit's RBSP as a string of bits, without its stop bit and the zeros after it."""
    bits = ''.join(f'{b:08b}' for b in unescape(unit[2:])).rstrip('0')
    if not bits.endswith('1'):
        sys.exit('a unit without its stop bit')
    return bits[:-1]


def unit_of(header, bits):
    """A unit from its header and its RBSP's bits, the stop bit and alignment added."""
    bits += '1'
    bits += '0' * (-len(bits) % 8)
    payload = bytes(int(bits[i:i + 8], 2) for i in range(0, len(bits), 8))
    return header + escape(payload)


def ue(value):
    """ue(v): an Exp-Golomb code."""
    value += 1
    return '0' * (value.bit_length() - 1) + format(value, 'b')


class Reader:
    """Reads a string of bits."""

    def __init__(self, bits):
        self.bits, self.at = bits, 0

    def u(self, n):
        value = int(self.bits[self.at:self.at + n], 2) if n else 0
        self.at += n
        return value

    def ue(self):
        zeros = 0
        while self.bits[self.at] == '0':
            zeros += 1
            self.at += 1
        self.at += 1
        return (1 << zeros) - 1 + self.u(zeros)


def with_restriction(unit, segmentation):
    """The sequence parameter set with a bitstream restriction (E.2.1): no fixed tiles, motion
    vectors past the picture's edges, no list restriction, then the segmentation given."""
    bits = body_bits(unit)
    if not bits.endswith('00'):
        sys.exit('a sequence parameter set not ending as x265 ends them')
    restriction = '1' + '000' + ue(segmentation) + ue(2) + ue(1) + ue(15) + ue(15)
    return unit_of(unit[:2], bits[:-2] + restriction + '0')


def with_tiles(unit, columns, rows):
    """The picture parameter set with tiles on (7.3.2.3.1), spaced evenly, filtered across."""
    bits = body_bits(unit)
    r = Reader(bits)
    r.ue()  # pps_pic_parameter_set_id
    r.ue()  # pps_seq_parameter_set_id
    r.u(1 + 1 + 3 + 1 + 1)  # dependent slices, output flag, extra bits, sign hiding, CABAC init
    r.ue()  # num_ref_idx_l0_default_active_minus1
    r.ue()  # num_ref_idx_l1_default_active_minus1
    r.ue()  # init_qp_minus26, as se(v) takes the same bits
    r.u(2)  # constrained intra prediction, transform skip
    if r.u(1):  # cu_qp_delta_enabled_flag
        r.ue()
    r.ue()  # pps_cb_qp_offset
    r.ue()  # pps_cr_qp_offset
    r.u(4)  # chroma offsets, weighted prediction and bi-prediction, transquant bypass
    at = r.at
    if bits[at] != '0':
        sys.exit('a picture parameter set with tiles already on')
    tiles = '1' + bits[at + 1] + ue(columns - 1) + ue(rows - 1) + '1' + '1'
    return unit_of(unit[:2], bits[:at] + tiles + bits[at + 2:])


def main():
    source, target, segmentation = sys.argv[1], sys.argv[2], int(sys.argv[3])
    tiles = tuple(int(n) for n in sys.argv[4:6]) if len(sys.argv) > 5 else None
    out = bytearray()
    with open(source, 'rb') as f:
        data = f.read()
    for unit in units(data):
        kind = (unit[0] >> 1) & 0x3F
        if kind == 33:
            unit = with_restriction(unit, segmentation)
        elif kind == 34 and tiles:
            unit = with_tiles(unit, *tiles)
        out += b'\x00\x00\x00\x01' + unit
    with open(target, 'wb') as f:
        f.write(out)


main()
