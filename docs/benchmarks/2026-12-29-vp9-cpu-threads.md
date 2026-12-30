# VP9 on up to 12 threads, 2026-12-29

`pieria-vp9` now decodes on up to 12 threads where it stopped at 8. On an aarch64 machine with 16
cores a transcode to 720 lines takes 0.96 times ffmpeg's wall time, from 1.09, and a decode 0.69,
from 0.84. A machine with 7 processors or fewer runs as before.

## Method

The film of `2026-12-28-vp9-jobs.md` (720 frames of 1920x818, 8 bits), and three clips of 10 s made
from it with libvpx: 3840x1636, 640x272, and one whose probabilities adapt after each frame.
Pieria and ffmpeg ran in turns. The machine had a load average of 4 before the runs, from
indexing; the least and the median of the runs were within 5 % of each other for ffmpeg and
Pieria alike. Wall time is the least of the runs, memory the largest peak.

The transcodes that are compared with ffmpeg's are `bench/compare.py`'s, which matches the bits
spent: medians of 7 runs before and 11 after.

## Threads

| Threads | Decode | Transcode to 720 lines | Decode, 3840x1636 |
|---:|---|---|---|
| 4 | 0.91 s, 49 MiB | 1.56 s, 129 MiB | |
| 8, before | 0.63 s, 67 MiB | 1.38 s, 147 MiB | 0.52 s, 198 MiB |
| 12, now | 0.52 s, 86 MiB | 1.26 s, 181 MiB | 0.41 s, 252 MiB |
| 16 | 0.46 s, 104 MiB | 1.23 s, 211 MiB | 0.36 s, 308 MiB |
| ffmpeg | 0.75 s, 126 MiB | 1.21 s, 453 MiB | 0.44 s, 289 MiB |

(These transcodes have no sound and ask for a bit rate, so the bits aren't matched.)

16 threads would be faster still, but at 3840x1636 they hold more memory than ffmpeg, which
`docs/decisions/speed-and-memory.md` rules out. The two other clips take the same time on 8, 12
and 16 threads, about half of ffmpeg's.

**The credits search stays at 8.** There it takes 0.49 s against ffmpeg's 0.75, and its peak was 76
to 92 MiB against 85. On 12 it would take 0.42 s and 94 to 112 MiB. Seek previews take the same
time on 4 threads as on 12.

## Against ffmpeg

| Job | Before | Now | ffmpeg |
|---|---|---|---|
| Transcode to 720 lines | 1.39 s, 173 MiB | 1.29 s, 209 MiB | 1.28 and 1.34 s, 453 MiB |
| Decode | 0.63 s, 73 MiB | 0.52 s, 89 MiB | 0.75 s, 126 MiB |

The transcodes spent 1.004 times ffmpeg's bytes for an SSIM of 0.9942 against 0.9940. Each decoded
sample of the four files is ffmpeg's.

## AV1 on the same machine

Earlier notes had no wall times for AV1 with this machine at rest. For the whole comparison's file
(10 bits), without a change to the decoder:

| Job | Pieria | ffmpeg | Ratio |
|---|---|---|---:|
| Decode | 0.54 s, 141 MiB | 0.59 s, 177 MiB | 0.92 |
| Credits search | 0.50 s, 139 MiB | 0.57 s, 145 MiB | 0.87 |
| Transcode to 720 lines | 1.29 s, 242 MiB | 1.29 s, 509 MiB | 1.00 |
