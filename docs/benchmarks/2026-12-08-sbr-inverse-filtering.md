# SBR's inverse filtering, 2026-12-08

With AAC-LC close to ffmpeg (`2026-12-08-aac-spectral.md`), HE-AAC is where Pieria is furthest
behind: about twice ffmpeg's time on the AVX-512 machine. Sampled with gdb on the low-power
x86-64 machine (a release build with line tables, a longer HE-AAC stereo file), the copies SBR
makes of the core's subbands, whitened by inverse filtering, took 18 % of the decode: a two-tap
prediction per source subband, summed in 64-bit floats one subband after another, then each
target subband whitened slot by slot.

- **Four predictions side by side:** the sums of four source subbands are made together, each
  of the eight sums (p11's and p22's imaginary parts were never read) in an array of four,
  which the compiler turns into vector instructions. Each lane adds the same terms in the same
  order as before, so the same bits.
- **Only the predictions used:** a source subband's prediction is made only where a target it
  feeds is whitened; at chirp factor 0 a target is the source as it is.
- **Targets in runs:** neighbouring targets that copy neighbouring sources at one chirp factor
  are whitened together, a slot at a time, which also vectorizes; the slots were whitened one
  target at a time before, with a column of 40 values copied out per source and an 11 KB
  array cleared per frame.
- **Sizes without `hypot`:** a prediction is dropped when a coefficient reaches 4. The squared
  size answers that unless it lies within 0.1 % of 16, where `hypot` still decides, so the
  answer is the one `hypot` gives.

## Method

As `2026-12-08-aac-tns.md`: the same files and commands, one thread, 7 runs each taking turns,
the first not counted; median wall time, processor time in brackets. Main is `a019975`, built
the same way (static `x86_64-unknown-linux-musl`, release, no `target-cpu`).

| Machine | Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|---|
| Low-power x86-64 | HE-AAC stereo | 1.17 s (1.18 s) | 1.07 s (1.08 s) | 1.19 s (1.38 s) | 0.99 → 0.90 |
| Low-power x86-64 | HE-AAC mono | 584 ms (590 ms) | 534 ms (530 ms) | 787 ms (950 ms) | 0.74 → 0.68 |
| Low-power x86-64 | HE-AACv2 | 1.52 s (1.52 s) | 1.46 s (1.46 s) | 1.13 s (1.32 s) | 1.35 → 1.29 |
| AVX-512 x86-64 | HE-AAC stereo | 323 ms (320 ms) | 295 ms (290 ms) | 172 ms (230 ms) | 1.87 → 1.71 |
| AVX-512 x86-64 | HE-AAC mono | 159 ms (150 ms) | 148 ms (140 ms) | 107 ms (160 ms) | 1.48 → 1.38 |
| AVX-512 x86-64 | HE-AACv2 | 362 ms (360 ms) | 343 ms (340 ms) | 178 ms (235 ms) | 2.04 → 1.93 |

Peak memory is unchanged (3.0 to 3.2 MiB; ffmpeg 16 to 56 MiB). AAC-LC has no SBR and doesn't
change.

## Same output

Main and this change write the same bytes (SHA-256) for the four files on both x86-64 machines,
and on the arm64 desktop for those files and each ADTS file in `pieria-aac`'s tests. A test
makes the copies both ways, the old one kept beside it, for a sample of headers and chirp
factors over slots holding zeros of both signs, very small and very large values, infinities and
values that aren't numbers: the same bits, any NaN taken as equal to any NaN. Another checks the
size test against `hypot` on 900,000 values within 0.25 % of the edge and their neighbours a few
bits away.

## What is left

On the low-power machine after this change, SBR's filter banks take 39 % of HE-AAC stereo's
decode (their rotations and the reordering around each FFT more than the FFTs), the envelope
adjustment 12 %, the copies 12 % and the levels' `exp2f` 4 %.
