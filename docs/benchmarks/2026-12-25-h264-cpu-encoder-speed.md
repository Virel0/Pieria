# H.264 encoding on the processor in libx264's time, 2026-12-25

`pieria-h264enc` with its quality above libx264's traded for time and with cheaper loops
(`docs/decisions/h264-cpu-encoder.md`), against the version of
`2026-12-25-h264-cpu-encoder-trials.md` before it. Clips and commands are those of
`2026-12-25-h264-cpu-encoder.md`: the host app's command, 210 pictures, 10 Mbit/s for 1080 lines
and 5 for 720, default threads. "SSIM" is of luma unless it says otherwise.

## Where the time went

Before the change, wall time, processor time and the cores that makes:

| Job | x86-64: ours | libx264 | aarch64: ours | libx264 |
|---|---|---|---|---|
| B, 1080 | 5.38 s, 21.1 s, 3.9 | 3.99 s, 14.1 s, 3.5 | 0.59 s, 6.5 s, 11.0 | 0.47 s, 5.0 s, 10.6 |
| C, 1080 | 7.09 s, 28.0 s, 4.0 | 4.90 s, 18.3 s, 3.7 | 0.74 s, 8.0 s, 10.8 | 0.57 s, 6.6 s, 11.6 |
| D, 1080 | 5.35 s, 21.0 s, 3.9 | 3.35 s, 11.3 s, 3.4 | 0.72 s, 6.3 s, 8.8 | 0.43 s, 4.1 s, 9.5 |
| B, 720 | 3.37 s, 13.0 s, 3.9 | 2.24 s, 8.1 s, 3.6 | 0.42 s, 4.5 s, 10.7 | 0.28 s, 2.8 s, 10.1 |
| C, 720 | 3.84 s, 14.9 s, 3.9 | 2.44 s, 9.0 s, 3.7 | 0.48 s, 4.8 s, 10.0 | 0.31 s, 3.3 s, 10.7 |
| D, 720 | 3.29 s, 12.7 s, 3.9 | 2.00 s, 6.9 s, 3.4 | 0.46 s, 4.1 s, 9.0 | 0.26 s, 2.4 s, 9.1 |

On x86-64 the encoder used more of the four cores than libx264 on every job, so the gap was
processor time and not threading: on B at 1080 lines its threads spent 0.2 s of 21 waiting. On
aarch64, with twelve threads, they stood idle for 1.0 to 2.5 s in all while the calling thread
compared pictures for the lengths of runs. Those comparisons are tasks now, and the idle time is
0.1 to 0.7 s.

## What each tool is worth

One tool taken out at a time, after the first savings that left the streams as they were: wall
time on x86-64, and the change in BD-rate by SSIM against libx264, in points; more is worse.

| Without | Time, 1080: B, C, D, % | Time, 720, % | Bits, 1080: B, C, D | Bits, 720 |
|---|---|---|---|---|
| Partitions smaller than a macroblock | −14, −24, −18 | −16, −24, −17 | +1.0, +6.9, +0.3 | +1.8, +2.7, +2.2 |
| Those in B pictures | −10, −16, −10 | −12, −16, −12 | −0.1, +3.3, −0.3 | −0.1, +1.2, +1.8 |
| Those where the whole leaves under 144 λ, not 72 | −4, −3, −4 | −6, −15, −3 | 0.0, +0.1, 0.0 | +0.3, +0.1, −0.4 |
| Halves in P pictures | −1, −2, −1 | −1, −2, −1 | 0.0, 0.0, −0.6 | +0.3, +0.5, +1.0 |
| 4x4 and 8x8 intra blocks but in key pictures | 0, −4, −1 | 0, −2, 0 | −0.1, −0.1, −0.4 | +0.2, +0.5, −1.1 |
| Intra in B pictures | −1, −4, −2 | −2, −4, −2 | −0.1, +0.2, −0.1 | +0.1, 0.0, −0.7 |
| Quarter samples | −8, −6, −4 | −10, −10, −7 | +4.0, +0.7, 0.0 | +7.8, +15.7, +10.2 |
| Quarters where no half is better | −3, −4, −3 | −3, −3, −2 | 0.0, −0.6, −3.1 | +0.8, +0.5, −0.4 |
| Half samples for partitions | −6, −7, −6 | −7, −10, −7 | +0.7, +1.1, +0.4 | +1.5, +2.2, +2.1 |
| Diagonal neighbours in the last whole-sample step | −3, −5, −3 | −3, −4, −3 | +0.2, +0.2, −0.6 | +0.8, +0.6, 0.0 |
| Hexagon steps after the third | 0, 0, 0 | +1, 0, +1 | −0.3, +0.1, −0.7 | +0.1, 0.0, +0.9 |
| The mean of two pictures | 0, +2, +1 | 0, +2, +1 | +1.8, +0.5, +1.8 | +2.7, +0.6, −0.6 |
| The 8x8 transform | −1, −2, −2 | −1, −1, −3 | −0.1, +0.1, +4.4 | +0.1, +0.3, +4.8 |
| The 4x4 transform | −4, −5, −3 | −5, −4, −3 | +14.7, +17.7, −0.8 | +13.0, +10.5, +2.4 |
| Search steps after the third in the look ahead | −1, −2, −1 | −1, −2, −1 | −0.1, −0.3, −0.8 | 0.0, 0.0, −0.2 |
| Half samples in the look ahead, at half size | 0, 0, +1 | +2, +2, +1 | −0.3, +5.1, +8.5 | +0.5, +1.1, +2.9 |

Times under some 4 % say little: builds of the same code that differed only in where the compiler
put it were up to 5 % apart on this processor.

Then the settings together, as wall time against libx264's on x86-64 with the 720 jobs scaled
beforehand for both, and BD-rate by SSIM:

| Version | Time, 1080: B, C, D | Time, 720 | SSIM, 1080 | SSIM, 720 |
|---|---|---|---|---|
| Everything, streams as before | 1.18, 1.35, 1.41 | 1.25, 1.34, 1.36 | −3.0, −13.9, −21.2 % | +4.2, −8.9, −4.2 % |
| Partitions from 288 λ in P and 576 in B, small intra blocks in key pictures, fewer quarters | 0.97, 0.89, 1.10 | 1.00, 0.92, 1.09 | −2.0, −12.0, −23.7 % | +5.9, −6.0, −2.5 % |
| And the look ahead by some macroblocks, faster loops | 0.90, 0.83, 1.03 | 0.94, 0.85, 1.04 | −2.0, −11.9, −24.5 % | +6.3, −6.0, −1.8 % |
| And partitions from 576 λ and 1152: chosen | 0.87, 0.79, 0.96 | 0.89, 0.82, 0.96 | −1.6, −9.4, −24.1 % | +7.1, −4.9, −2.4 % |

The last is the first at which all six are under libx264's time.

Also tried with the second row's settings and left out: comparing half the rows of a block in the
search (1 to 3 % of the time for about 1 point), partitions at whole samples (1 to 2 % for about 1
point) and skipping from 28 λ (0 to 4 %, up to 1.4 points on D).

## Quality

BD-rate against libx264's veryfast preset, less is better:

| Job | SSIM, luma: before, now | SSIM, all planes: before, now | VMAF: before, now |
|---|---|---|---|
| B, 1080 | −3.0, −1.6 % | +9.8, +10.9 % | −7.5, −6.3 % |
| C, 1080 | −13.9, −9.4 % | −9.2, −6.0 % | −6.2, −3.4 % |
| D, 1080 | −21.2, −24.1 % | −7.2, −9.1 % | −14.2, −13.7 % |
| B, 720 | +4.2, +7.1 % | +9.9, +12.0 % | −3.1, −0.8 % |
| C, 720 | −8.9, −4.9 % | −7.7, −4.8 % | −14.5, −11.6 % |
| D, 720 | −4.2, −2.4 % | +1.2, +3.3 % | −12.7, −11.2 % |

By VMAF all six take no more bits than libx264, by SSIM of luma five do. B at 720 lines didn't
before either and is worse now. By SSIM of all planes B and D at 720 lines and B at 1080 do worse.

## Time and memory

Input that is already scaled, wall time, processor time; x86-64 with 4 cores and no AVX, the
machine reserved, the fastest of three runs:

| Job | Now | libx264 | Wall against libx264 | Two other layouts |
|---|---|---|---:|---:|
| B, 1080 | 3.43 s, 13.5 s | 3.96 s, 14.2 s | 0.87 x | 0.84, 0.85 x |
| C, 1080 | 3.81 s, 15.0 s | 4.82 s, 18.1 s | 0.79 x | 0.78, 0.79 x |
| D, 1080 | 3.22 s, 12.6 s | 3.36 s, 11.3 s | 0.96 x | 0.95, 0.96 x |
| B, 720 | 1.76 s, 6.9 s | 1.97 s, 7.1 s | 0.89 x | 0.86, 0.88 x |
| C, 720 | 1.81 s, 7.1 s | 2.19 s, 8.1 s | 0.82 x | 0.81, 0.83 x |
| D, 720 | 1.71 s, 6.7 s | 1.79 s, 5.9 s | 0.96 x | 0.96, 0.98 x |

"Two other layouts" are the same code built with SSE4.1, and with that and `popcnt`, allowed
everywhere, which changes little but where its functions lie.

aarch64, 16 cores, with other work on the machine (load average 15), so provisional; the fastest
of 15 runs:

| Job | Now | libx264 | Wall against libx264 |
|---|---|---|---:|
| B, 1080 | 0.38 s, 4.3 s | 0.48 s, 5.1 s | 0.80 x |
| C, 1080 | 0.42 s, 4.7 s | 0.56 s, 6.7 s | 0.75 x |
| D, 1080 | 0.40 s, 4.1 s | 0.43 s, 4.1 s | 0.95 x |
| B, 720 | 0.20 s, 2.3 s | 0.26 s, 2.4 s | 0.77 x |
| C, 720 | 0.20 s, 2.2 s | 0.28 s, 2.9 s | 0.71 x |
| D, 720 | 0.22 s, 2.2 s | 0.24 s, 2.0 s | 0.90 x |

With ffmpeg scaling to 720 lines, as on the earlier pages, libx264 runs inside the ffmpeg that
scales and this encoder reads the pictures from another through a pipe, which counts against it:

| Job | x86-64: now, libx264 | Wall | aarch64: now, libx264 | Wall |
|---|---|---:|---|---:|
| B, 720 | 2.34 s, 2.23 s | 1.05 x | 0.29 s, 0.27 s | 1.06 x |
| C, 720 | 2.40 s, 2.45 s | 0.98 x | 0.27 s, 0.29 s | 0.91 x |
| D, 720 | 2.30 s, 2.00 s | 1.15 x | 0.29 s, 0.26 s | 1.11 x |

Peak memory is 87 to 93 MiB at 1080 lines and 139 to 145 at 720 on x86-64, scaling included,
against libx264's 385 to 387 and 234 to 246; on aarch64 122 to 132 and 157 to 165 against 566 to
651 and 326 to 327.

## With the picture before asked what the rest takes

The table above is of the encoder before its limit on a picture's bits asked the picture before
(`docs/decisions/h264-cpu-encoder.md`). That changes ordinary streams too, as a costly patch no
longer has the rest of a picture coded coarser. BD-rate against libx264's veryfast preset, and
wall time against its on x86-64 with input already scaled, the two versions timed in turn:

| Job | SSIM, luma: before, now | SSIM, all planes | VMAF | Wall: before, now |
|---|---|---|---|---|
| B, 1080 | −1.6, −1.5 % | +10.9, +11.0 % | −6.3, −6.2 % | 0.86, 0.88 x |
| C, 1080 | −9.4, −12.4 % | −6.0, −9.0 % | −3.4, −7.3 % | 0.79, 0.80 x |
| D, 1080 | −24.1, −20.4 % | −9.1, −6.4 % | −13.7, −11.2 % | 0.97, 0.99 x |
| B, 720 | +7.1, +7.0 % | +12.0, +11.9 % | −0.8, −0.9 % | 0.89, 0.90 x |
| C, 720 | −4.9, −6.9 % | −4.8, −6.3 % | −11.6, −12.5 % | 0.81, 0.83 x |
| D, 720 | −2.4, −2.5 % | +3.3, +2.9 % | −11.2, −11.8 % | 0.97, 0.98 x |

So on scaled input the encoder is within libx264's time and memory on all six jobs. What the speed
rule still lacks is B at 720 lines by SSIM, and the 720 jobs with Pieria's own scaling in place of
the pipe, which isn't measured yet.
