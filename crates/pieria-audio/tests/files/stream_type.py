"""Copies a transport stream from ffmpeg's muxer, its one program's first elementary stream
given another stream type and, if any are given, these descriptors in place of its own. The
section's CRC is worked out again, as H.222.0's annex A defines it. Standard library only.

    python3 stream_type.py IN OUT TYPE [DESCRIPTORS_HEX]
"""

import sys


def crc32(data):
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            crc = (crc << 1) ^ 0x04C11DB7 if crc & 0x80000000 else crc << 1
            crc &= 0xFFFFFFFF
    return crc


def section_start(packet):
    """Where a packet starting a section has it: after its adaptation field and pointer."""
    at = 4 + (1 + packet[4] if packet[3] & 0x20 else 0)
    return at + 1 + packet[at]


def main():
    source, out, stream_type = sys.argv[1], sys.argv[2], int(sys.argv[3], 0)
    descriptors = bytes.fromhex(sys.argv[4]) if len(sys.argv) > 4 else None
    data = bytearray(open(source, "rb").read())
    map_pid = None
    for at in range(0, len(data), 188):
        packet = data[at:at + 188]
        pid = (packet[1] & 0x1F) << 8 | packet[2]
        if not packet[1] & 0x40:
            continue
        start = section_start(packet)
        if pid == 0:
            map_pid = (packet[start + 10] & 0x1F) << 8 | packet[start + 11]
        elif pid == map_pid:
            length = (packet[start + 1] & 0x0F) << 8 | packet[start + 2]
            section = packet[start:start + 3 + length - 4]
            es = 12 + ((section[10] & 0x0F) << 8 | section[11])
            section[es] = stream_type
            if descriptors is not None:
                own = (section[es + 3] & 0x0F) << 8 | section[es + 4]
                section[es + 5:es + 5 + own] = descriptors
                section[es + 3] = 0xF0 | len(descriptors) >> 8
                section[es + 4] = len(descriptors) & 0xFF
                length = len(section) + 4 - 3
                section[1] = section[1] & 0xF0 | length >> 8
                section[2] = length & 0xFF
            section += crc32(section).to_bytes(4, "big")
            packet[start:] = section + b"\xff" * (188 - start - len(section))
            data[at:at + 188] = packet
    open(out, "wb").write(data)


main()
