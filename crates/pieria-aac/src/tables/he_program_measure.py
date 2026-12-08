"""Observes HE-AAC behind program configurations with ffmpeg's decoder as a black box: AudioToolbox's
HE-AAC files (stereo, mono, and mono with parametric stereo) with a program in their configs or
frames, against the same files without one, and programs that change, or come in a frame of a
stream with a channel configuration.

    python3 he_program_measure.py

Prints what it found (docs/observations/aac-program-config.md records it). The decoder's tests
splice the same programs into the same files and compare with ffmpeg's decode of the files
without them, tests/files/at-he-*-ffmpeg.f32, which this shows ffmpeg's decode with them
equals.

AAC is defined only by the paid ISO/IEC 14496-3, so nothing here comes from it or from any
decoder's source (docs/decisions/mp3-and-aac-sources.md). Standard library only.
"""

import array
import os
import subprocess
import tempfile

import probe
from program_measure import (EMPTY, STEREO, Bits, adts_frames, bit_string, mka, program, rejoin,
                             say, with_program)

MONO = dict(EMPTY, front=[(0, 0)])
FILES = (("stereo", "at-he-stereo-48k-clicks.aac", STEREO, 6, 2),
         ("mono", "at-he-mono-44k-chirp.aac", MONO, 7, 1),
         ("mono with parametric stereo", "at-hev2-stereo-44k-sine.aac", MONO, 7, 1))


def decoded(data, suffix):
    """ffmpeg's decode: interleaved samples, and each frame's (samples, channels, rate)."""
    with tempfile.NamedTemporaryFile(suffix=suffix, delete=False) as f:
        f.write(data)
        path = f.name
    p = subprocess.run([probe.FFMPEG, "-hide_banner", "-loglevel", "error", "-i", path, "-f",
                        "f32le", "-"], capture_output=True)
    q = subprocess.run(["ffprobe", "-v", "error", "-show_entries",
                        "frame=nb_samples,channels,sample_rate", "-of", "csv=p=0", path],
                       capture_output=True, text=True).stdout.split()
    os.unlink(path)
    a = array.array("f")
    a.frombytes(p.stdout[:len(p.stdout) // 4 * 4])
    return list(a), sorted(set(q))


def per_frame(got, want, frames, channels=2):
    """The largest difference in each output frame of 2048 samples a channel."""
    n = 2048 * channels
    return ["%.0e" % max((abs(a - b) for a, b in zip(got[n * f:n * f + n], want[n * f:n * f + n])),
                         default=0.0) for f in range(frames)]


def retag(payload, tag):
    """A raw frame whose first element takes tag `tag`."""
    b = bit_string(payload)
    return Bits().raw(b[:3] + format(tag, "04b") + b[7:]).bytes()


def config(object_type, rate, prog, sbr_rate=None):
    """An AudioSpecificConfig with channel configuration 0 and program `prog`; with object type
    5, the explicit SBR form, its output rate index."""
    x = Bits().put(object_type, 5).put(rate, 4).put(0, 4)
    if sbr_rate is not None:
        x.put(sbr_rate, 4).put(2, 5)
    x.put(0, 3)
    program(x, element=False, **prog)
    return x.bytes()


def plain(rate, core):
    """An AudioSpecificConfig of AAC LC with channel configuration `core`, saying nothing of
    SBR."""
    return Bits().put(2, 5).put(rate, 4).put(core, 4).put(0, 3).bytes()


def forms():
    """Each file with a program in each form, against the file without one."""
    for name, path, prog, rate, core in FILES:
        frames = adts_frames(path)
        want, shape = decoded(rejoin(frames), ".aac")
        say("  %s: %s without a program" % (name, shape))
        payloads = [p for _, p in frames]
        out_rate = rate - 3
        for form, data, suffix in (
                ("Matroska, configuration 0 and the program",
                 mka(config(2, rate, prog), payloads, probe.RATES[rate], core), ".mka"),
                ("Matroska, object type 5 and the program",
                 mka(config(5, rate, prog, out_rate), payloads, probe.RATES[rate], core), ".mka"),
                ("ADTS 0, the program in every frame",
                 rejoin([(h, with_program(p, prog)) for h, p in frames], 0), ".aac"),
                ("ADTS 0, the program in the first frame",
                 rejoin([(h, with_program(p, prog) if i == 0 else p)
                         for i, (h, p) in enumerate(frames)], 0), ".aac"),
                ("ADTS 0, tag 0 then tag 1 from frame 3",
                 rejoin([(h, with_program(p, prog) if i == 0 else
                          with_program(retag(p, 1), dict(prog, front=[(prog["front"][0][0], 1)]))
                          if i == 3 else retag(p, 1) if i > 3 else p)
                         for i, (h, p) in enumerate(frames)], 0), ".aac"),
                ("ADTS with its configuration, the program in frame 3",
                 rejoin([(h, with_program(p, prog) if i == 3 else p)
                         for i, (h, p) in enumerate(frames)]), ".aac"),
                ("ADTS with its configuration, the program in frame 0",
                 rejoin([(h, with_program(p, prog) if i == 0 else p)
                         for i, (h, p) in enumerate(frames)]), ".aac"),
                ("Matroska, its configuration, the program in frame 0",
                 mka(plain(rate, core), [with_program(p, prog) if i == 0 else p
                                         for i, p in enumerate(payloads)],
                     probe.RATES[rate], core), ".mka"),
                ("Matroska, its configuration, the program in frame 3",
                 mka(plain(rate, core), [with_program(p, prog) if i == 3 else p
                                         for i, p in enumerate(payloads)],
                     probe.RATES[rate], core), ".mka")):
            got, shape = decoded(data, suffix)
            diffs = per_frame(got, want, len(frames))
            same = all(float(d) == 0 for d in diffs) and len(got) == len(want)
            say("    %-52s %s, %s" % (form, shape, "the same samples" if same else
                                       "differs by frame: %s" % " ".join(diffs)))


def silent_single(tag):
    """A single channel element of silence, as bits."""
    x = Bits().put(0, 3).put(tag, 4)
    probe.ics_long(x, 100, 0)
    return bit_string(x.put(0, 3).bytes())[:len(x)]


def others():
    """AudioToolbox's stereo file behind programs that aren't one pair: a single before the
    pair, and a change to a single from frame 3."""
    frames = adts_frames("at-he-stereo-48k-clicks.aac")
    three = dict(EMPTY, front=[(0, 0), (1, 0)])
    data = rejoin([(h, with_program(Bits().raw(silent_single(0) + bit_string(p)).bytes(), three)
                    if i == 0 else Bits().raw(silent_single(0) + bit_string(p)).bytes())
                   for i, (h, p) in enumerate(frames)], 0)
    got, shape = decoded(data, ".aac")
    say("  a silent single, then the pair: %s, %d samples" % (shape, len(got)))
    mono = adts_frames("at-he-mono-44k-chirp.aac")
    data = rejoin([(h, with_program(p, STEREO) if i == 0 else p) for i, (h, p) in
                   enumerate(frames[:3])] + [(frames[3][0], with_program(mono[3][1], MONO))]
                  + [(frames[i][0], mono[i][1]) for i in range(4, 8)], 0)
    got, shape = decoded(data, ".aac")
    say("  the pair, then a single from frame 3: %s, %d samples" % (shape, len(got)))


def main():
    say("HE-AAC behind programs")
    forms()
    say("Other programs")
    others()


if __name__ == "__main__":
    main()
