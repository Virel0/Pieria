# SBR's envelope adjustment, 2026-12-08

On the low-power x86-64 machine (gdb sampling a release build with line tables, a longer
HE-AAC stereo file), SBR's envelope adjustment took 12 % of HE-AAC stereo's decode and the
levels it starts from 4 %, most of that `exp2f`. Each slot made its smoothed gains and noise
levels for all 64 subbands and returned them by copy (a call to the C library's `memcpy`, slow in
the static musl builds), then adjusted the range's subbands one at a time with a branch for
sinusoids and a remainder for the noise table's place. Each envelope summed its energies
subband by subband, reading the slots across.

- **Smoothing over the range alone,** into arrays the slot loop keeps, rather than returned for
  all 64 subbands; a transient's gains and an unsmoothed slot's are read where they are.
- **The slot's subbands together:** the noise table wraps around at most once in a slot, so the
  range is adjusted in at most two runs over contiguous parts of the table, with the sinusoids'
  turns from a table of the four phases, the sinusoid or noise picked by a select. These runs
  vectorize.
- **Energies slot by slot:** each envelope's energies are added a slot at a time across its
  bands, from -0 as `Iterator::sum` starts, so each subband adds its slots in the same order.
- **Powers from tables:** the levels' `envelope_energy` and `noise_ratio` come from tables of
  their 256 values each, made once by calling them.

## Method

As `2026-12-08-aac-tns.md`: the same files and commands, one thread, 7 runs each taking turns,
the first not counted; median wall time, processor time in brackets. Main is `a019975`, built
the same way (static `x86_64-unknown-linux-musl`, release, no `target-cpu`). This change doesn't
include those to inverse filtering or the filter banks; they touch different files.

| Machine | Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|---|
| Low-power x86-64 | HE-AAC stereo | 1.17 s (1.18 s) | 1.10 s (1.10 s) | 1.19 s (1.39 s) | 0.98 → 0.92 |
| Low-power x86-64 | HE-AAC mono | 585 ms (590 ms) | 548 ms (550 ms) | 787 ms (950 ms) | 0.74 → 0.70 |
| Low-power x86-64 | HE-AACv2 | 1.52 s (1.52 s) | 1.48 s (1.48 s) | 1.13 s (1.32 s) | 1.35 → 1.32 |
| AVX-512 x86-64 | HE-AAC stereo | 319 ms (320 ms) | 291 ms (290 ms) | 172 ms (230 ms) | 1.85 → 1.69 |
| AVX-512 x86-64 | HE-AAC mono | 160 ms (160 ms) | 145 ms (140 ms) | 107 ms (155 ms) | 1.49 → 1.35 |
| AVX-512 x86-64 | HE-AACv2 | 360 ms (360 ms) | 345 ms (340 ms) | 174 ms (230 ms) | 2.06 → 1.98 |

Peak memory is unchanged (3.0 to 3.3 MiB; ffmpeg 16 to 56 MiB).

## Same output

Main and this change write the same bytes (SHA-256) for the four files on both x86-64 machines,
and on the arm64 desktop for those files and each ADTS file in `pieria-aac`'s tests. A test runs
the adjustment and the old one, kept beside the tests, frame after frame over random headers,
gain settings, header changes, up to five envelopes with transients and sinusoids, fewer slots
than the envelopes reach, and levels and slots holding zeros of both signs, very small and very
large values, infinities and values that aren't numbers: the same bits, any NaN taken as equal
to any NaN. Another checks the tables against the functions for all 256 values.

## What is left

Each slot still stores its envelope's smoothing levels (512 bytes) for the slots after it, a
`memcpy` per slot.
