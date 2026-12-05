"""Writes reference.txt: ffmpeg's decode of each AC-3 file in the folder given, sampled; or with
`eac3` after the folder, reference-eac3.txt, the same for each E-AC-3 file.

For each file and decoding choice, one line per channel, in the decoder's channel order (AC-3's,
by location for E-AC-3's added channels, LFE last), as the decoder hands them out:

    FILE CHOICE CHANNEL RMS SAMPLE...

CHOICE is `default` (ffmpeg's defaults: dynamic range applied), `drc0` (-drc_scale 0),
`drc0.5`, or `heavy` (-heavy_compr 1). RMS is over the whole channel; the samples are 24 taken
evenly from first to last. Standard library only.
"""

import array
import math
import os
import subprocess
import sys

# ffmpeg orders channels by its own numbering; AC-3 by table 4.3, LFE last, and E-AC-3's
# dependent substreams by the bits of their channel map (table E.1.4).
FFMPEG_ORDER = {"L": 0, "R": 1, "C": 2, "LFE": 3, "LRS": 4, "RRS": 5, "S": 8, "LS": 9, "RS": 10}
# Table E.1.4's channel map bits from the top, each with its channel or pair.
LOCATIONS = [["L"], ["C"], ["R"], ["LS"], ["RS"], ["LC", "RC"], ["LRS", "RRS"], ["S"], ["TS"],
             ["LSD", "RSD"], ["LW", "RW"], ["VHL", "VHR"], ["VHC"], ["LTS", "RTS"], ["LFE2"],
             ["LFE"]]
MODES = {0: ["L", "R"], 1: ["C"], 2: ["L", "R"], 3: ["L", "C", "R"], 4: ["L", "R", "S"],
         5: ["L", "C", "R", "S"], 6: ["L", "R", "LS", "RS"], 7: ["L", "C", "R", "LS", "RS"]}
CHOICES = {"default": [], "drc0": ["-drc_scale", "0"], "drc0.5": ["-drc_scale", "0.5"],
           "heavy": ["-heavy_compr", "1"]}
POINTS = 24


def channels(path):
    """The channels of the file's first frame, in AC-3's order."""
    with open(path, "rb") as f:
        head = f.read(8)
    acmod = head[6] >> 5
    bits = int.from_bytes(head[6:8], "big")
    at = 3 + 2 * ((acmod & 1 and acmod != 1) + bool(acmod & 4) + (acmod == 2))
    lfe = (bits >> (15 - at)) & 1
    return MODES[acmod] + (["LFE"] if lfe else [])


def eac3_channels(path):
    """The channels of the file's first programme: independent substream 0 and its dependents."""
    with open(path, "rb") as f:
        data = f.read()
    present = set()
    at = 0
    while at + 12 <= len(data):
        bits = int.from_bytes(data[at:at + 12], "big")

        def field(pos, n):
            return (bits >> (96 - pos - n)) & ((1 << n) - 1)
        strmtyp, size = field(16, 2), field(21, 11) * 2 + 2
        acmod, lfe = field(36, 3), field(39, 1)
        if at > 0 and strmtyp != 1:
            break
        names = MODES[acmod] + (["LFE"] if lfe else [])
        # dialnorm and compre at 45, then compr; again in dual mono; then chanmape.
        pos = 50
        pos += 1 + 8 * field(pos, 1)
        if acmod == 0:
            pos += 5
            pos += 1 + 8 * field(pos, 1)
        if strmtyp == 1 and field(pos, 1):
            chanmap = field(pos + 1, 16)
            names = [n for i, pair in enumerate(LOCATIONS) if chanmap >> (15 - i) & 1
                     for n in pair]
        present.update(names)
        at += size
    return [n for pair in LOCATIONS for n in pair if n in present]


def decode(path, options, fmt):
    # The format is named: a short edited file can look like another to ffmpeg's probe.
    command = ["ffmpeg", "-hide_banner", "-loglevel", "error", *options, "-f", fmt, "-i", path,
               "-f", "f32le", "-"]
    out = subprocess.run(command, capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    return samples


def main():
    folder = sys.argv[1]
    fmt = sys.argv[2] if len(sys.argv) > 2 else "ac3"
    for name in sorted(os.listdir(folder)):
        # ffmpeg doesn't decode enhanced coupling ("not implemented").
        if not name.endswith("." + fmt) or "ecpl" in name:
            continue
        path = os.path.join(folder, name)
        names = eac3_channels(path) if fmt == "eac3" else channels(path)
        n = len(names)
        # ffmpeg's channel j is the decoder's channel order[j].
        order = sorted(range(n), key=lambda i: FFMPEG_ORDER[names[i]])
        choices = ["default", "drc0"]
        if name == "dynrng.ac3":
            choices.append("drc0.5")
        if name == "compr.ac3":
            choices.append("heavy")
        if name == "crafted-7.1-dynrng.eac3":
            # ffmpeg applies each substream's own dynamic range words, not those of the last
            # dependent substream to all of them as E.2.8.5 asks.
            choices.remove("default")
        for choice in choices:
            samples = decode(path, CHOICES[choice], fmt)
            length = len(samples) // n
            lines = {}
            for j, i in enumerate(order):
                channel = samples[j::n]
                rms = math.sqrt(sum(s * s for s in channel) / length)
                picks = [channel[k * (length - 1) // (POINTS - 1)] for k in range(POINTS)]
                lines[i] = " ".join([name, choice, str(i), f"{rms:.9g}"] +
                                    [f"{s:.9g}" for s in picks])
            for i in range(n):
                print(lines[i])


main()
