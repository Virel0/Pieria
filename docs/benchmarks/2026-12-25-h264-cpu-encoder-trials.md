# H.264 encoding on the processor with fewer trials, 2026-12-25

`pieria-h264enc` trying less for each macroblock (`docs/decisions/h264-cpu-encoder.md`), against
the version of `2026-12-25-h264-cpu-encoder-simd.md` before it, which tried nearly everything
nearly everywhere. Clips and commands are those of `2026-12-25-h264-cpu-encoder.md`.

## What was tried and what came of it

Counted at 10 Mbit/s and 1080 lines before the change, of the macroblocks of clip C, slow and
lightly noisy:

| Trial | P pictures | B pictures | Chosen, P and B |
|---|---:|---:|---:|
| Quarters and halves | 100 % | 100 % | 4.8 %, 2.6 % |
| Small intra blocks | 81 % | 79 % | 20.5 %, 2.3 %, all intra types |

Each change by itself, BD-rate by SSIM of luma at constant quantisers over the first 60 pictures
of 1080 lines against the version just before it, and processor time at one thread on aarch64:

| Change | B, C, D: bits | B, C, D: time |
|---|---|---|
| Small intra blocks in B pictures only where a whole one beats inter | 0.0, 0.0, 0.0 % | −1, −20, 0 % |
| A quarter tries the lists of the whole macroblock's best | +0.3, +0.9, +0.3 % | −6, −9, −5 % |
| Partitions reuse the half samples around the whole macroblock's vector | none, same streams | −2, −5, −4 % |
| Partitions from 72 λ on, not 48 | +0.1, 0.0, +0.1 % | −6, 0, −2 % |
| Two quarter samples, towards the better halves, not four | +0.1, −0.1, 0.0 % | −2, −2, −2 % |

Partitions are now also searched to half samples only, and tried only where one quarter's
differences are an eighth above another's. A quarter above in place of an eighth saved 9 % of the
time on C and 2 % on B and D, but took 1.4 % more bits on D at 720 lines, so it stayed an eighth.

Direct prediction without a search beside macroblocks whose search found nothing better was the one
that needed care. Where any neighbour with direct prediction would do, clip C took 29 % less time
and clip D 0.2 % more bits by the table's measure. But over 210 pictures at 720 lines the version
with it took 11 % more bits on D than the one before all this, against 3 % without it: a wrong
vector was handed on and on. Asking that the macroblocks left and above were searched themselves
lets every other one at most go without. That costs D 0.2 % and saves 2 to 7 % of the time.

Three weights gave bits back. P_Skip and B_Skip taken early from 24 λ down, not 40, saved 4 % on B
at 1080 lines for 7 % of its time. At 720 lines, 4 bits held against every B macroblock that isn't
direct saved 1.1 and 1.4 % on C and D, and 3 bits instead of 10 against intra macroblocks in P
pictures 1.1 and 2.2 % on B and C.

Tried and left out: skipping from a higher cost on (12 % more bits on B), partitions only where a
quarter's whole vector differs (6 % more on C), and 4x4 blocks only after 8x8 ones did well, fewer
intra modes, half the rows in the look ahead's comparison of runs and leaving blocks uncoded whose
difference is small, which gained too little each.

## One thread

Processor time at 10 Mbit/s and 1080 lines on aarch64, the least of several runs beside other work:

| Clip | Before | Now |
|---|---:|---:|
| B, clean | 1.78 s | 1.51 s |
| C, lightly noisy | 4.02 s | 2.04 s |
| D, cuts | 4.74 s | 3.64 s |

## Quality

BD-rate against libx264's veryfast preset with the host app's command at four rates; less is
better. "Before" is of the same clips and the same libx264 streams, before the buffer's change too:

| Job | SSIM, luma: before, now | SSIM, all planes: before, now | VMAF: before, now |
|---|---|---|---|
| B, 1080 | +0.4, −3.0 % | +13.8, +9.8 % | −7.4, −7.5 % |
| C, 1080 | −12.6, −13.9 % | −8.4, −9.2 % | −7.2, −6.2 % |
| D, 1080 | −20.5, −21.2 % | −6.1, −7.2 % | −13.9, −14.2 % |
| B, 720 | +4.8, +4.2 % | +10.8, +9.9 % | −4.5, −3.1 % |
| C, 720 | −7.8, −8.9 % | −6.1, −7.7 % | −14.0, −14.5 % |
| D, 720 | −4.0, −4.2 % | +1.3, +1.2 % | −13.5, −12.7 % |

The clips are made afresh for each work folder and their noise differs, by which D's figures move
up to 4 points; compare only runs over the same files.

## The host app's command

As before, 210 pictures at 10 Mbit/s for 1080 lines and 5 for 720, default threads: wall time,
processor time and peak memory. x86-64, 4 cores without AVX, the machine reserved, the fastest of
two runs; "before" is from the page of the vector code:

| Job | Now | Before | libx264 | Wall against libx264 |
|---|---|---|---|---:|
| B, 1080 | 5.38 s, 21.1 s, 87 MiB | 5.63 s | 3.99 s, 14.1 s, 390 MiB | 1.35 x |
| C, 1080 | 7.09 s, 28.0 s, 91 MiB | 13.39 s | 4.90 s, 18.3 s, 400 MiB | 1.45 x |
| D, 1080 | 5.35 s, 21.0 s, 93 MiB | 7.11 s | 3.35 s, 11.3 s, 388 MiB | 1.59 x |
| B, 720 | 3.37 s, 13.0 s, 139 MiB | 3.74 s | 2.24 s, 8.1 s, 255 MiB | 1.50 x |
| C, 720 | 3.84 s, 14.9 s, 142 MiB | 6.00 s | 2.44 s, 9.0 s, 242 MiB | 1.57 x |
| D, 720 | 3.29 s, 12.7 s, 147 MiB | 4.01 s | 2.00 s, 6.9 s, 239 MiB | 1.65 x |

aarch64, 16 cores, other work on the machine throughout (load average below 9 before each run), so
provisional; the fastest of 21 runs or more:

| Job | Now | Before | libx264 | Wall against libx264 |
|---|---|---|---|---:|
| B, 1080 | 0.59 s, 6.5 s, 120 MiB | 0.72 s | 0.47 s, 5.0 s, 646 MiB | 1.25 x |
| C, 1080 | 0.74 s, 8.0 s, 121 MiB | 1.46 s | 0.57 s, 6.6 s, 567 MiB | 1.31 x |
| D, 1080 | 0.72 s, 6.3 s, 126 MiB | 0.96 s | 0.43 s, 4.1 s, 651 MiB | 1.68 x |
| B, 720 | 0.42 s, 4.5 s, 156 MiB | 0.50 s | 0.28 s, 2.8 s, 327 MiB | 1.51 x |
| C, 720 | 0.48 s, 4.8 s, 166 MiB | 0.61 s | 0.31 s, 3.3 s, 326 MiB | 1.55 x |
| D, 720 | 0.46 s, 4.1 s, 165 MiB | 0.49 s | 0.26 s, 2.4 s, 327 MiB | 1.73 x |

The speed rule isn't met yet. No trial tried since gains 2 % of the time at no cost in bits: the
profile is flat, with the entropy coder's residuals, the samples at half places, the look ahead and
the deblocking filter's strengths first.
