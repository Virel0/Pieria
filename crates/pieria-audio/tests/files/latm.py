"""Puts an ADTS file's raw AAC frames into LOAS frames of LATM, with the StreamMuxConfig choices
docs/observations/aac-latm.md tried against ffmpeg's decoder, for make.sh to carry them in
transport streams and Matroska. Standard library only.

    python3 latm.py IN.aac OUT.latm [OPTION=VALUE]...

Options (each 0 unless given):
    version=N    audioMuxVersion 0 or 1; version 1 pads the AudioSpecificConfig by asc_pad bits
    asc_pad=N    bits of padding after the AudioSpecificConfig, in version 1
    explicit=N   the explicit HE-AAC form: object type 5, its output rate index N, then LC
    every=N      a StreamMuxConfig every N elements (1 when 0), the first in element `late`
    late=N       how many elements come before the first config
    other=N      N bits of other data after each payload, declared in the config
    crc=1        a CRC byte in the config
    short=N      each payload's length written N bytes short
    fixed=1      frame length type 1: every frame padded to the longest, its length in the config
    subframes=N  N + 1 frames to an element
    stored=HEX   write a Matroska file instead: an A_MS/ACM track (format tag 0x1602) whose
                 WAVEFORMATEX ends with these bytes as its AudioSpecificConfig, a LOAS frame to
                 a block, 1024 samples apart at the rate in the ADTS header
"""

import struct
import sys


class Bits:
    def __init__(self):
        self.bits = []

    def put(self, value, width):
        self.bits.extend((value >> i) & 1 for i in range(width - 1, -1, -1))

    def to_bytes(self):
        bits = self.bits + [0] * (-len(self.bits) % 8)
        return bytes(int("".join(map(str, bits[i:i + 8])), 2) for i in range(0, len(bits), 8))


def adts(path):
    """The raw frames of an ADTS file, and its first header's profile, rate index and
    channels."""
    data = open(path, "rb").read()
    frames, at, header = [], 0, None
    while at + 7 <= len(data):
        size = ((data[at + 3] & 3) << 11) | (data[at + 4] << 3) | (data[at + 5] >> 5)
        start = at + (7 if data[at + 1] & 1 else 9)
        header = header or ((data[at + 2] >> 6) + 1, (data[at + 2] >> 2) & 15,
                            ((data[at + 2] & 1) << 2) | (data[at + 3] >> 6))
        frames.append(data[start:at + size])
        at += size
    return header, frames


def value(w, v):
    """A LATM value: its bytes less one in 2 bits, then the bytes."""
    n = max(1, (v.bit_length() + 7) // 8)
    w.put(n - 1, 2)
    w.put(v, 8 * n)


def config(w, header, o, fixed):
    profile, rate, channels = header
    asc = Bits()
    if o["explicit"]:
        asc.put(5, 5), asc.put(rate, 4), asc.put(channels, 4), asc.put(o["explicit"], 4)
        asc.put(profile, 5)
    else:
        asc.put(profile, 5), asc.put(rate, 4), asc.put(channels, 4)
    asc.put(0, 3)
    w.put(o["version"], 1)
    if o["version"]:
        w.put(0, 1)  # audioMuxVersionA
        value(w, 0xFF)  # taraBufferFullness
    w.put(1, 1), w.put(o["subframes"], 6), w.put(0, 4), w.put(0, 3)
    if o["version"]:
        value(w, len(asc.bits) + o["asc_pad"])
    w.bits.extend(asc.bits)
    if o["version"]:
        w.put(0, o["asc_pad"])
    if fixed:
        w.put(1, 3), w.put(fixed, 9)
    else:
        w.put(0, 3), w.put(0xFF, 8)
    w.put(1 if o["other"] else 0, 1)
    if o["other"]:
        if o["version"]:
            value(w, o["other"])
        else:
            w.put(0, 1), w.put(o["other"], 8)
    w.put(1 if o["crc"] else 0, 1)
    if o["crc"]:
        w.put(0xA5, 8)


def matroska(frames, stored, rate, channels):
    """A Matroska file of one A_MS/ACM track, each of `frames` a block."""
    def size(n):
        return bytes([0x01, 0, 0, 0]) + n.to_bytes(4, "big")
    def element(tag, body):
        return tag + size(len(body)) + body
    def uint(v):
        return v.to_bytes(max(1, (v.bit_length() + 7) // 8), "big")
    ebml = element(b"\x1a\x45\xdf\xa3", element(b"\x42\x82", b"matroska"))
    wave = (0x1602).to_bytes(2, "little") + channels.to_bytes(2, "little") + \
        rate.to_bytes(4, "little") + bytes(8) + len(stored).to_bytes(2, "little") + stored
    audio = element(b"\xe1", element(b"\xb5", struct.pack(">d", rate)) +
                    element(b"\x9f", uint(channels)))
    track = element(b"\xae", element(b"\xd7", b"\x01") + element(b"\x73\xc5", b"\x01") +
                    element(b"\x83", b"\x02") + element(b"\x86", b"A_MS/ACM") +
                    element(b"\x63\xa2", wave) + audio)
    info = element(b"\x15\x49\xa9\x66", element(b"\x2a\xd7\xb1", uint(1000000)))
    blocks = b"".join(element(b"\xa3", b"\x81" + struct.pack(">h", i * 1024 * 1000 // rate) +
                               b"\x80" + f) for i, f in enumerate(frames))
    cluster = element(b"\x1f\x43\xb6\x75", element(b"\xe7", b"\x00") + blocks)
    return ebml + element(b"\x18\x53\x80\x67", info + element(b"\x16\x54\xae\x6b", track) +
                          cluster)


def main():
    source, out = sys.argv[1:3]
    o = dict.fromkeys(["version", "asc_pad", "explicit", "every", "late", "other", "crc",
                       "short", "fixed", "subframes"], 0)
    stored = None
    for arg in sys.argv[3:]:
        key, v = arg.split("=")
        if key == "stored":
            stored = bytes.fromhex(v)
        else:
            o[key] = int(v)
    header, frames = adts(source)
    fixed = max(map(len, frames)) if o["fixed"] else 0
    n = o["subframes"] + 1
    loas = []
    for i in range(0, len(frames) - n + 1, n):
        element = i // n
        w = Bits()
        carries = element >= o["late"] and (element - o["late"]) % (o["every"] or 1) == 0
        w.put(0 if carries else 1, 1)
        if carries:
            config(w, header, o, fixed)
        for frame in frames[i:i + n]:
            if fixed:
                frame += bytes(fixed - len(frame))
            else:
                left = len(frame) - o["short"]
                while left >= 255:
                    w.put(255, 8)
                    left -= 255
                w.put(left, 8)
            for b in frame:
                w.put(b, 8)
        w.put(0x5A5A, o["other"])
        body = w.to_bytes()
        loas.append(bytes([0x56, 0xE0 | len(body) >> 8, len(body) & 255]) + body)
    if stored is not None:
        rate = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025,
                8000][header[1]]
        open(out, "wb").write(matroska(loas, stored, rate, header[2]))
    else:
        open(out, "wb").write(b"".join(loas))


main()
