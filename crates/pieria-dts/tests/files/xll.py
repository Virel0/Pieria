"""Writes the lossless (XLL) test streams, xll-*.dtshd, with xll_writer.py, and
xll-reference.txt: for each stream and channel, in the decoder's order (by speaker bit, lowest
first), the speaker bit, the sample count and the CRC-32 of the samples as 32-bit little-endian
integers. Then checks that ffmpeg's decoder gives every stream back as written, channel for
channel. Standard library only, and ffmpeg.

    python3 xll.py

xll-split.dtshd holds a frame split across substreams, which the decoder refuses. Every
other stream but two is lossless alone, from PCM made here (tones and noise), so the reference
is that PCM. The two others carry the residual over a lossy core that ffmpeg's DTS encoder
writes, as Blu-ray streams do: the residual is the PCM less ffmpeg's integer decode of the core,
and xll-core*.s32 hold that decode (24-bit samples, planar per frame, channel by channel in
speaker bit order), which the tests hand the decoder as the core.
"""

import array
import math
import os
import random
import struct
import subprocess
import sys
import tempfile
import zlib

from xll_writer import encode, substream, xll_frame

HERE = os.path.dirname(os.path.abspath(__file__))
FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
QUIET = ["-nostdin", "-hide_banner", "-loglevel", "error"]
R = random.Random(2026)
FRAME = 512


def tone(bits, n=FRAME, scale=0.5):
    """A tone with a little noise at `bits` bits."""
    f, phase, amp = R.uniform(0.002, 0.04), R.uniform(0, 6.3), (1 << (bits - 1)) * scale
    return [int(amp * math.sin(f * i + phase) + R.gauss(0, amp / 200)) for i in range(n)]


def bits_of(mask):
    return [1 << b for b in range(32) if mask >> b & 1]


def lossless(name, sets, frames=3, segments=2, length=256, split=False, speakers=0x7, level=0.5,
             crcs=0, fixed_lsb=0):
    """A lossless-only stream: each frame's PCM per set (by original channel), encoded."""
    out, pcm = [], {}
    for _ in range(frames):
        residuals, lsbs = [], []
        for cs in sets:
            res = cs.get("resolution", cs["bits"])
            x = [tone(res, segments * length, level) for _ in range(cs["nch"])]
            for b, ch in zip(bits_of(cs["mask"]), x):
                pcm.setdefault(b, []).extend(v << (cs["bits"] - res) for v in ch)
            if split:
                widths, adjust = cs["lsb"]
                shifts = [fixed_lsb if fixed_lsb else w - 1 + a if a and w else w + a
                          for w, a in zip(widths, adjust)]
                low = [[R.randint(0, (1 << w) - 1) if w else 0 for _ in ch]
                       for w, ch in zip(widths, x)]
                # The decoder puts each channel back as MSB << shift + LSB << adjust.
                msb = [[v >> s for v in ch] for s, ch in zip(shifts, x)]
                for b, m, l, s, a in zip(bits_of(cs["mask"]), msb, low, shifts, adjust):
                    pcm[b][-len(m):] = [(u << s) + (v << a) for u, v in zip(m, l)]
                residuals.append(encode(cs, msb))
                lsbs.append(low)
            else:
                residuals.append(encode(cs, x))
        frame = xll_frame([dict(cs) for cs in sets], residuals, segments, length,
                          lsbs if split else None, mask_bits=cs_mask_bits(sets), crcs=crcs,
                          fixed_lsb=fixed_lsb)
        out.append(substream(frame, sum(c["nch"] for c in sets), sets[0]["bits"], speakers,
                             core=False))
    write(name, b"".join(out), pcm)


def cs_mask_bits(sets):
    return max(max(cs["mask"] for cs in sets).bit_length(), 1)


def write(name, data, pcm):
    open(os.path.join(HERE, name), "wb").write(data)
    REFERENCE.extend(
        f"{name} {i} {bit} {len(samples)} {zlib.crc32(struct.pack(f'<{len(samples)}i', *samples)):08x}"
        for i, (bit, samples) in enumerate(sorted(pcm.items())))
    EXPECTED[name] = pcm


REFERENCE = []
EXPECTED = {}

# Table 6-22's bits of a Blu-ray 7.1 stream's two sets: C, L, R, LFE1 and the side surrounds
# over the core, then the rear surrounds downmixed into the side ones.
PRIMARY = 0x627
REAR = 0x180
# ffmpeg's output order for the primary set's channels: L, R, C, LFE1, Lss, Rss.
FF_PRIMARY = [0x2, 0x4, 0x1, 0x20, 0x200, 0x400]
# D.11's DmixTable and InvDmixTbl entries of index 216, -3 dB: 23170 and 92682.
SCALE, INVERSE, COEFFICIENT = 0x100 | 217, 92682, 23170


def ffmpeg_decode(data, channels, width, extra=()):
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "in.dtshd")
        open(path, "wb").write(data)
        out = subprocess.run([FFMPEG, *QUIET, *extra, "-f", "dts", "-i", path, "-f", "s32le", "-"],
                             capture_output=True, check=True).stdout
    v = array.array("i")
    v.frombytes(out)
    if sys.byteorder != "little":
        v.byteswap()
    return [[x >> (32 - width) for x in v[c::channels]] for c in range(channels)]


def core_frames(pcm, frames):
    """ffmpeg's DTS encoder's core frames for 5.1 `pcm` (C, L, R, LFE, Ls, Rs, 24-bit)."""
    order = [1, 2, 0, 3, 4, 5]  # FL FR FC LFE SL SR
    n = len(pcm[0])
    raw = struct.pack(f"<{6 * n}i", *(pcm[c][i] << 8 for i in range(n) for c in order))
    with tempfile.TemporaryDirectory() as folder:
        src, dst = os.path.join(folder, "in.s32"), os.path.join(folder, "out.dts")
        open(src, "wb").write(raw)
        subprocess.run([FFMPEG, *QUIET, "-f", "s32le", "-ar", "48000", "-ch_layout", "5.1(side)",
                        "-i", src, "-c:a", "dca", "-strict", "-2", "-b:a", "1509k", "-f", "dts",
                        dst], check=True)
        data = open(dst, "rb").read()
    cores, at = [], 0
    while len(cores) < frames:
        size = (int.from_bytes(data[at + 4:at + 8], "big") >> 4 & 0x3FFF) + 1
        cores.append(data[at:at + size])
        at += size
    return cores


def over_core(name, width, frames=3):
    """A 7.1 stream as Blu-ray carries it: 5.1 over ffmpeg's lossy core, side surrounds holding
    the rear ones downmixed at -3 dB, every channel scaled by -3 dB."""
    n = frames * FRAME
    x = {b: tone(width, n, 0.3) for b in bits_of(PRIMARY | REAR)}
    rear = {0x200: x[0x80], 0x400: x[0x100]}
    scale = COEFFICIENT / 32768
    mix = {b: [scale * (v + scale * r) for v, r in zip(x[b], rear.get(b, [0] * n))]
           for b in bits_of(PRIMARY)}
    up = 24 - width
    cores = core_frames([[int(v) << up for v in mix[b]] for b in (1, 2, 4, 0x20, 0x200, 0x400)],
                        frames)
    zero = [dict(nch=6, bits=24, mask=PRIMARY, original=0)]
    oracle = b"".join(c + substream(xll_frame([dict(cs) for cs in zero], [[[0] * FRAME] * 6]),
                                    6, 24, 0xF, core=True) for c in cores)
    decoded = ffmpeg_decode(oracle, 6, 24)
    core = {b: decoded[i] for i, b in enumerate(FF_PRIMARY)}
    u = (INVERSE * COEFFICIENT + (1 << 15)) >> 16
    half = (1 << up) >> 1
    residual = {b: [v + ((r * u + (1 << 14)) >> 15) - ((((c * INVERSE + (1 << 15)) >> 16) + half) >> up)
                    for v, r, c in zip(x[b], rear.get(b, [0] * n), core[b])]
                for b in bits_of(PRIMARY)}
    # Each primary channel's row: its scale, then the rear pair's coefficients into it.
    codes = []
    for b in bits_of(PRIMARY):
        codes += [SCALE, SCALE if b == 0x200 else 0x100, SCALE if b == 0x400 else 0x100]
    sets = [dict(nch=6, bits=width, mask=PRIMARY, original=0),
            dict(nch=2, bits=width, mask=REAR, primary=0, hier=1,
                 dmix=dict(embedded=1, codes=codes))]
    out = []
    for f, c in enumerate(cores):
        cut = slice(f * FRAME, (f + 1) * FRAME)
        res = [[residual[b][cut] for b in bits_of(PRIMARY)], [x[0x80][cut], x[0x100][cut]]]
        out.append(c + substream(xll_frame([dict(cs) for cs in sets], res), 8, width, 0xF, True))
    write(name, b"".join(out), x)
    planar = [v for f in range(frames) for b in bits_of(PRIMARY) for v in core[b][f * FRAME:(f + 1) * FRAME]]
    open(os.path.join(HERE, name.replace(".dtshd", ".s32")), "wb").write(
        struct.pack(f"<{len(planar)}i", *planar))


# ffmpeg's channel names in its output order for the layouts these streams decode to.
LAYOUTS = {
    "stereo": ["FL", "FR"], "3.0": ["FL", "FR", "FC"], "quad": ["FL", "FR", "BL", "BR"],
    "quad(side)": ["FL", "FR", "SL", "SR"], "5.1": ["FL", "FR", "FC", "LFE", "BL", "BR"],
    "5.1(side)": ["FL", "FR", "FC", "LFE", "SL", "SR"],
    "7.1": ["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"],
}
# Table 6-22's bits each of ffmpeg's names can stand for.
NAMES = {"FL": [0x2], "FR": [0x4], "FC": [0x1], "LFE": [0x20], "SL": [0x200, 0x8],
         "SR": [0x400, 0x10], "BL": [0x80, 0x8], "BR": [0x100, 0x10]}


def ffmpeg_speakers(path, mask):
    """The speaker bit of each channel of ffmpeg's decode of `path`, in its output order."""
    layout = subprocess.run(["ffprobe", "-v", "error", "-f", "dts", "-show_entries",
                             "stream=channel_layout", "-of", "csv=p=0", path],
                            capture_output=True, check=True, text=True).stdout.strip()
    bits = []
    for name in LAYOUTS[layout]:
        found = [b for b in NAMES[name] if mask & b and b not in bits]
        assert len(found) >= 1, (path, layout, name)
        bits.append(found[0])
    return bits


def check():
    """ffmpeg's decode of each stream must give each speaker's channel as the reference has it.
    ffmpeg's decoder gives the first frame of a stream over a core as the core alone, so that
    frame is left out there (`docs/observations/dts-lossless.md`)."""
    bad = 0
    for name, pcm in EXPECTED.items():
        path = os.path.join(HERE, name)
        data = open(path, "rb").read()
        width = max(len(format(max(map(abs, v)), "b")) for v in pcm.values()) + 1
        width = 16 if width <= 16 else 24
        got = ffmpeg_decode(data, len(pcm), width)
        skip = FRAME if "core" in name else 0
        speakers = ffmpeg_speakers(path, sum(pcm))
        for bit, samples in zip(speakers, got):
            if samples[skip:] != pcm[bit][skip:]:
                print(f"{name}: ffmpeg's decode differs for speaker {bit:#x}", file=sys.stderr)
                bad += 1
    return bad


def split():
    """xll-split.dtshd: a substream holding only the first part of its lossless frame, the rest
    being due in the next substream, as a peak bit rate buffer spreads frames."""
    pcm = [tone(24) for _ in range(2)]
    frame = xll_frame([dict(nch=2, bits=24, mask=0x6)], [pcm])
    data = substream(frame[:len(frame) - 64], 2, 24, 0x2, core=False)
    open(os.path.join(HERE, "xll-split.dtshd"), "wb").write(data)


def main():
    lossless("xll-stereo.dtshd", [dict(nch=2, bits=24, mask=0x6)], speakers=0x2)
    lossless("xll-prediction.dtshd", [dict(
        nch=6, bits=24, mask=0x3F, adapt=[15, 0, 0, 3, 0, 1], fixed=[0, 1, 2, 0, 3, 0],
        refl=[[60, -20, 9, 4, -3, 2, 1, 0, 1, -1, 2, 0, 0, 1, 0], [], [], [5, 6, 7], [], [-90]],
        pw=dict(order=[3, 1, 5, 0, 2, 4], coeffs=[17, -50, 63]),
        code=[("rice", None, None), ("linear",), ("hybrid", None, 0, 25, 8),
              ("rice", None, None), ("linear",), ("hybrid", None, None, 25, 8)])],
             speakers=0xF, level=0.05)
    lossless("xll-common.dtshd", [dict(nch=3, bits=24, mask=0x7, common=True, reuse=True,
                                       adapt=[2, 5, 0], refl=[[1, 2], [3, 4, 5, 6, 7], []])],
             segments=4, length=128, speakers=0x3)
    lossless("xll-lsb.dtshd", [dict(nch=3, bits=24, mask=0x7, fixed=[1, 0, 2],
                                    lsb=([4, 3, 0], [2, 0, 3]))], split=True, speakers=0x3)
    lossless("xll-20bit.dtshd", [dict(nch=2, bits=24, resolution=20, mask=0x6, adapt=[2, 0],
                                      refl=[[40, -10], []])], speakers=0x2)
    lossless("xll-96k.dtshd", [dict(nch=2, bits=24, mask=0x6, rate=13, fixed=[2, 2])],
             frames=2, length=512, speakers=0x2)
    lossless("xll-16bit.dtshd", [dict(nch=2, bits=16, mask=0x6, fixed=[1, 1]),
                                 dict(nch=2, bits=16, mask=0x18, primary=0, hier=1)],
             speakers=0x6)
    over_core("xll-core.dtshd", 24)
    over_core("xll-core16.dtshd", 16)
    lossless("xll-crc.dtshd", [dict(nch=2, bits=24, mask=0x6, adapt=[3, 0],
                                    refl=[[20, -9, 4], []], lsb=([3, 3], [0, 0]))],
             split=True, speakers=0x2, crcs=2, fixed_lsb=3)
    split()
    with open(os.path.join(HERE, "xll-reference.txt"), "w") as f:
        f.write("\n".join(REFERENCE) + "\n")
    sys.exit(1 if check() else 0)


main()
