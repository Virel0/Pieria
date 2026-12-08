"""Writes latm-damage.txt: LATM transport streams damaged in set ways, and how many of their
frames ffmpeg decodes as it decodes them undamaged, for tests/latm.rs to compare Pieria's
with. A decoded frame counts when it is within 1% of the undamaged decode's peak, sample for
sample, of one of the undamaged decode's frames: so a frame decoded behind a damaged config,
at another rate or from other data, doesn't, and frames after a lost one do, though the noise
of perceptual noise substitution then differs. Standard
library only; run it from this folder (make.sh does).

One line per case:

    FILE FRAMES EDIT...

EDIT is `drop:N` (transport packet N left out), `xor:OFFSET:BYTE` (a byte flipped) or
`set:OFFSET:HEX` (bytes written over), offsets into the file as it was, hex in lowercase.
The edits are made in order, the packet left out last.
"""

import array
import subprocess



def damage(data, edits):
    data = bytearray(data)
    dropped = []
    for edit in edits:
        kind, *args = edit.split(":")
        if kind == "xor":
            data[int(args[0])] ^= int(args[1])
        elif kind == "set":
            at, raw = int(args[0]), bytes.fromhex(args[1])
            data[at:at + len(raw)] = raw
        else:
            dropped.append(int(args[0]))
    for n in sorted(dropped, reverse=True):
        del data[n * 188:(n + 1) * 188]
    return bytes(data)


CHANNELS = {"aac-latm.ts": 2, "latm-he-v1.ts": 2, "latm-lc.ts": 1}
SAMPLES = {"aac-latm.ts": 1024, "latm-he-v1.ts": 2048, "latm-lc.ts": 1024}


def decoded(name, data):
    out = subprocess.run(["ffmpeg", "-v", "quiet", "-f", "mpegts", "-i", "-", "-f", "f32le", "-"],
                         input=data, capture_output=True).stdout
    samples = array.array("f")
    samples.frombytes(out[:len(out) // 4 * 4])
    n = SAMPLES[name] * CHANNELS[name]
    return [samples[i:i + n] for i in range(0, len(samples) - n + 1, n)]


def frames(name, edits):
    clean = decoded(name, open(name, "rb").read())
    peak = max(abs(x) for f in clean for x in f)
    got = decoded(name, damage(open(name, "rb").read(), edits))
    def near(frame):
        return any(max(abs(a - b) for a, b in zip(frame, c)) <= 0.01 * peak for c in clean)
    return sum(near(f) for f in got)


def loas_offsets(name):
    """Each LOAS frame's file offset and size, in the stream with packet ID 0x100."""
    data = open(name, "rb").read()
    where, payload = [], bytearray()
    for p in range(0, len(data), 188):
        packet = data[p:p + 188]
        if ((packet[1] & 0x1F) << 8 | packet[2]) != 0x100:
            continue
        start = 4 + (1 + packet[4] if packet[3] & 0x20 else 0)
        if packet[1] & 0x40:
            start += 9 + packet[start + 8]
        where.extend(range(p + start, p + 188))
        payload.extend(packet[start:])
    found, at = [], 0
    while at + 3 <= len(payload) and payload[at] == 0x56 and payload[at + 1] >> 5 == 7:
        size = 3 + ((payload[at + 1] & 0x1F) << 8 | payload[at + 2])
        found.append((where[at], size, where, at))
        at += size
    return found


def main():
    cases = []
    for name in CHANNELS:
        for n in range(len(open(name, "rb").read()) // 188):
            cases.append((name, [f"drop:{n}"]))
    loas = loas_offsets("aac-latm.ts")
    where = loas[0][2]
    # Each byte of the first two configs ffmpeg's muxer wrote (frames 0 and 20) flipped, bit by
    # bit: the config takes the element's first 46 bits.
    for frame in (0, 20):
        at = loas[frame][3]
        for byte in range(3, 9):
            for bit in range(8):
                cases.append(("aac-latm.ts", [f"xor:{where[at + byte]}:{1 << bit}"]))
    # A false sync word in each frame's body, its length running to the file's end and to
    # 5 bytes, then a config claiming two programs; and each frame's own sync word cleared.
    for _, size, _, at in loas[1:-1]:
        mid = where[at + size // 2]
        if all(where[at + size // 2 + i] == mid + i for i in range(8)):
            cases.append(("aac-latm.ts", [f"set:{mid}:56f7bf"]))
            cases.append(("aac-latm.ts", [f"set:{mid}:56e0052008ff00"]))
        cases.append(("aac-latm.ts", [f"set:{where[at]}:0000"]))
    with open("latm-damage.txt", "w") as f:
        for name, edits in cases:
            f.write(" ".join([name, str(frames(name, edits)), *edits]) + "\n")


main()
