"""Confirms SBR's syntax and its measured code books together: makes mono HE-AAC ADTS files
with Apple's encoder (ffmpeg's `aac_at`, profile 4) from tones, noise, chirps and clicks, at
every core rate it takes and three bit rates, and reads every frame's SBR extension with the
layout docs/observations/aac-sbr.md records and the code books in sbr_books.rs. Each must end
within the last byte of its fill element. The band counts each header needs are measured with
sbr_bands.py, once per header and core rate.

    python3 sbr_syntax.py

Prints the frames read and how often each part of the syntax was seen. Standard library only;
it takes a few minutes.
"""

import collections
import os
import re
import subprocess
import sys
import tempfile

import sbr_bands
import syntax

HERE = os.path.dirname(os.path.abspath(__file__))
FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
RATES = [16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000]
BIT_RATES = ["16k", "32k", "64k"]
NAMES = {("envelope", 0, "f"): "ENVELOPE_1_5_FREQUENCY", ("envelope", 0, "t"): "ENVELOPE_1_5_TIME",
         ("envelope", 1, "f"): "ENVELOPE_3_FREQUENCY", ("envelope", 1, "t"): "ENVELOPE_3_TIME",
         ("noise", 1, "f"): "NOISE_FREQUENCY", ("noise", 1, "t"): "NOISE_TIME"}


def rust_books():
    text = open(os.path.join(HERE, "sbr_books.rs")).read()
    found = {}
    for name, body in re.findall(r"static (\w+): \[[^=]*= \[(.*?)\];", text, re.S):
        found[name] = {c: int(v) for c, v in re.findall(r"\(0b([01]+), \d+, (-?\d+)\)", body)}
    return {k: found[v] for k, v in NAMES.items()}


BOOKS = rust_books()


class Reader(syntax.Reader):
    def code(self, key):
        book, c = BOOKS[key], ""
        while c not in book:
            c += str(self.get(1))
            if len(c) > 24:
                raise ValueError("no codeword")
        return book[c]


def grid(r, seen):
    """The time grid: (frame class, envelopes, their frequency resolutions)."""
    cls = r.get(2)
    seen["frame class %d" % cls] += 1
    if cls == 0:
        n = 1 << r.get(2)
        return cls, n, [r.get(1)] * n
    rel = 0
    if cls == 3:
        r.get(4)
        n0, n1 = r.get(2), r.get(2)
        r.get(2 * (n0 + n1))
        rel = n0 + n1
    else:
        r.get(2)
        rel = r.get(2)
        r.get(2 * rel)
    n = rel + 1
    r.get(n.bit_length())
    res = [r.get(1) for _ in range(n)]
    # Class 1 gives its resolutions from the last envelope back (aac-sbr.md, "Time grids").
    return cls, n, res[::-1] if cls == 1 else res


def channel(r, counts, amp, seen):
    """One channel's SBR data after the reserved bits."""
    low, high, nq = counts
    cls, n_env, res = grid(r, seen)
    n_noise = 1 if n_env == 1 else 2
    dt_env = [r.get(1) for _ in range(n_env)]
    dt_noise = [r.get(1) for _ in range(n_noise)]
    r.get(2 * nq)
    # One envelope in a fixed grid is always in 1.5 dB steps (aac-sbr.md, "Envelopes").
    step = 0 if n_env == 1 and cls == 0 else amp
    for e in range(n_env):
        n = high if res[e] else low
        if dt_env[e]:
            for _ in range(n):
                r.code(("envelope", step, "t"))
        else:
            r.get(7 if step == 0 else 6)
            for _ in range(n - 1):
                r.code(("envelope", step, "f"))
        seen["envelope across %s, %s dB" % ("time" if dt_env[e] else "frequency",
                                             "1.5" if step == 0 else "3")] += 1
    for e in range(n_noise):
        if dt_noise[e]:
            for _ in range(nq):
                r.code(("noise", 1, "t"))
        else:
            r.get(5)
            for _ in range(nq - 1):
                r.code(("noise", 1, "f"))
    if r.get(1):
        r.get(high)
        seen["sinusoids"] += 1
    if r.get(1):
        n = r.get(4)
        if n == 15:
            n += r.get(8)
        r.get(8 * n)
        seen["extended data"] += 1


def sbr(payload, rate, state, seen):
    """Reads one SBR extension (after its type) as a mono stream's."""
    r = Reader(payload)
    if r.get(1):
        amp, start, stop, xover = r.get(1), r.get(4), r.get(4), r.get(3)
        r.get(2)
        e1, e2 = r.get(1), r.get(1)
        fs, alter, nb = (r.get(2), r.get(1), r.get(2)) if e1 else (2, 1, 2)
        if e2:
            r.get(6)
        key = (rate, start, stop, xover, fs, alter, nb)
        if key not in state["counts"]:
            got = sbr_bands.counts(syntax.RATES.index(rate), start, stop, xover, fs, alter, nb)
            if got is None:
                raise ValueError("header %r not measured" % (key,))
            state["counts"][key] = got[:3]
        state["header"] = (amp, state["counts"][key])
        seen["headers"] += 1
    if state.get("header") is None:
        raise ValueError("data before a header")
    if r.get(1):
        r.get(4)
    amp, counts = state["header"]
    channel(r, counts, amp, seen)
    return r.n - r.p


def fills(data, rate):
    """The bits of each fill element of a mono frame whose extension type is 13 (SBR), after
    the type."""
    out = []
    r = syntax.Reader(data)
    while True:
        element = r.get(3)
        if element == 7:
            return out
        tag = r.get(4)
        if element in (0, 3):
            syntax.channel(r, rate, collections.Counter())
        elif element == 6:
            bits = "".join(str(r.get(1)) for _ in range(8 * (tag + (r.get(8) - 1 if tag == 15
                                                                      else 0))))
            if bits[:4] == "1101":
                out.append(bits[4:])
        else:
            raise ValueError("element %d in a mono frame" % element)


def read_file(data, state, seen):
    """Reads every SBR extension of an ADTS file; each must end in its last byte."""
    for rate, payload in syntax.frames(data):
        for bits in fills(payload, rate):
            padded = bits + "0" * (-len(bits) % 8)
            packed = bytes(int(padded[i:i + 8], 2) for i in range(0, len(padded), 8))
            try:
                left = sbr(packed, rate, state, seen) - (len(padded) - len(bits))
                if not 0 <= left < 8:
                    raise ValueError("%d bits left" % left)
                seen["frames read"] += 1
            except (ValueError, EOFError) as e:
                seen["frames failed: %s" % e] += 1


def main():
    seen = collections.Counter()
    tmp = tempfile.mkdtemp()
    path = os.path.join(tmp, "x.aac")
    for rate in RATES:
        for bits in BIT_RATES:
            for name, src in syntax.SOURCES.items():
                p = subprocess.run(
                    [FFMPEG, "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i",
                     src.format(r=rate), "-t", "0.6", "-ac", "1", "-c:a", "aac_at",
                     "-profile:a", "4", "-b:a", bits, path], capture_output=True)
                if p.returncode:
                    seen["refused by the encoder"] += 1
                    continue
                state = {"counts": {}, "header": None}
                read_file(open(path, "rb").read(), state, seen)
                seen["files"] += 1
        print(rate, dict(seen), file=sys.stderr, flush=True)
    for k, v in sorted(seen.items()):
        print("%s: %d" % (k, v))


if __name__ == "__main__":
    main()
