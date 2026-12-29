# Decoding Monkey's Audio against ffmpeg, 2026-12-29

Pieria's decoder (`docs/decisions/monkeys-audio.md`) meets the speed rule
(`docs/decisions/speed-and-memory.md`) at every level on both machines. On one thread it takes 0.95
to 0.99 of ffmpeg's wall time on x86-64 and 0.12 to 0.68 of its processor time on aarch64, and at
most two fifths of its memory on x86-64. A command that uses several threads takes 0.33 to 0.42 of
ffmpeg's wall time there.

## Method

Five minutes of synthetic 44.1 kHz 16-bit stereo and 100 seconds of 96 kHz 24-bit stereo, encoded by the maker's tool at each of its levels, 1 (fast) to 5 (insane). Every command ran
to `/dev/null` with nothing else running (load average under 1.0 before each set on x86-64).

- **One thread**: `pieria pcm FILE --format s16le` (`f32le` for 24 bits), which decodes on one
  thread, against `ffmpeg -i FILE -f s16le -`, five runs each in turn. The outputs are the same
  bytes (MD5) for every file.
- **Several threads**: `pieria loudness FILE` at its default, four on this machine, against
  `ffmpeg -i FILE -af ebur128=peak=true -f null -`, three runs each.
- Low-power x86-64: 4 cores, ffmpeg 9.1. Desktop-class aarch64: ffmpeg 9.0.2, the crate's `decode`
  example with `threads 1` and `threads 4`.

## Results

Low-power x86-64, one thread, median wall time and largest memory:

| Level | Pieria | ffmpeg | Pieria over ffmpeg |
|---|---|---|---|
| 1, 16 bits | 1.41 s, 10.2 MB | 1.46 s, 54.6 MB | 0.97 |
| 2, 16 bits | 1.93 s, 10.1 MB | 2.04 s, 54.7 MB | 0.95 |
| 3, 16 bits | 2.09 s, 10.1 MB | 2.18 s, 54.5 MB | 0.96 |
| 4, 16 bits | 3.27 s, 12.4 MB | 3.36 s, 53.6 MB | 0.97 |
| 5, 16 bits | 7.70 s, 18.6 MB | 7.92 s, 61.7 MB | 0.97 |
| 2, 24 bits | 1.47 s, 10.6 MB | 1.52 s, 55.1 MB | 0.97 |
| 5, 24 bits | 5.69 s, 22.6 MB | 5.76 s, 64.5 MB | 0.99 |

The same machine, loudness at the defaults:

| Level | Pieria | ffmpeg | Pieria over ffmpeg |
|---|---|---|---|
| 2, 16 bits | 1.10 s, 15.2 MB | 2.61 s, 57.2 MB | 0.42 |
| 4, 16 bits | 1.22 s, 21.7 MB | 3.49 s, 58.7 MB | 0.35 |
| 5, 16 bits | 2.64 s, 39.7 MB | 8.04 s, 66.9 MB | 0.33 |

Desktop-class aarch64, one thread, processor time, with the maker's own decoder beside it:

| Level | Pieria | ffmpeg | Maker's decoder |
|---|---|---|---|
| 1 | 0.49 s | 0.72 s | 0.48 s |
| 2 | 0.61 s | 0.97 s | 0.68 s |
| 3 | 0.64 s | 1.64 s | 0.78 s |
| 4 | 0.92 s | 5.05 s | 1.45 s |
| 5 | 2.8 s | 23.7 s | 3.85 s |

With four threads there, level 5 takes 0.85 s and 35 MB against ffmpeg's 39.8 MB.

The margins on one thread of the x86-64 machine are small, 1 % to 5 %, but the same in every run:
best and median times differ by at most 0.02 s. Why the ratios differ so much between the machines
wasn't looked into.
