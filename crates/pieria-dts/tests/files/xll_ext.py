"""Writes xll-ext-reference.txt: ffmpeg's decode of the xll-ext-* streams the crate's frame
writer makes, lossless audio of zero residual over cores with XBR, XCH or XXCH, which ffmpeg
gives as its fixed-point decode of the core and its extensions. One line per channel, in the
decoder's order (by speaker bit, lowest first): the file, the channel's index, its speaker bit,
its sample count and the CRC-32 of its 24-bit samples as 32-bit little-endian integers, as
xll-reference.txt has them. With the argument `x96`, xll-x96-reference.txt, the same for the
xll-x96* streams, lossless audio at 96 kHz over 48 kHz cores. Standard library only, and
ffmpeg.

    python3 xll_ext.py > xll-ext-reference.txt
    python3 xll_ext.py x96 > xll-x96-reference.txt
"""

import array
import struct
import subprocess
import sys
import zlib

# Each stream and the speaker bit (table 6-22) of each of ffmpeg's channels, in its order:
# 5.1(side) FL FR FC LFE SL SR, 6.1 FL FR FC LFE BC SL SR, 7.1 FL FR FC LFE BL BR SL SR (the
# XXCH header names the core's surrounds as the side pair).
FILES = {
    "xll-ext-xbr.dtshd": [0x2, 0x4, 0x1, 0x20, 0x8, 0x10],
    "xll-ext-xch.dtshd": [0x2, 0x4, 0x1, 0x20, 0x40, 0x8, 0x10],
    "xll-ext-xxch.dtshd": [0x2, 0x4, 0x1, 0x20, 0x80, 0x100, 0x200, 0x400],
}
# 5.1(side), 5.0(side) FL FR FC SL SR, and 7.1 with the core's surrounds as the side pair.
X96 = {
    "xll-x96.dtshd": [0x2, 0x4, 0x1, 0x20, 0x8, 0x10],
    "xll-x96-loud.dtshd": [0x2, 0x4, 0x1, 0x8, 0x10],
    "xll-x96-hra.dtshd": [0x2, 0x4, 0x1, 0x20, 0x80, 0x100, 0x200, 0x400],
}


def decode(path, channels):
    out = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-f",
                          "dts", "-i", path, "-f", "s32le", "-"],
                         capture_output=True, check=True).stdout
    v = array.array("i")
    v.frombytes(out)
    if sys.byteorder != "little":
        v.byteswap()
    return [[x >> 8 for x in v[c::channels]] for c in range(channels)]


def main():
    files = X96 if sys.argv[1:] == ["x96"] else FILES
    for name, bits in files.items():
        decoded = dict(zip(bits, decode(name, len(bits))))
        for i, bit in enumerate(sorted(decoded)):
            samples = decoded[bit]
            crc = zlib.crc32(struct.pack(f"<{len(samples)}i", *samples))
            print(f"{name} {i} {bit} {len(samples)} {crc:08x}")


main()
