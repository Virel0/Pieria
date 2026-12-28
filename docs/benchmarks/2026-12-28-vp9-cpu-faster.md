# VP9 on the processor against ffmpeg, third pass, 2026-12-28

`pieria-vp9` now takes 10.05 s for a 1080p-class film on one thread of the small x86-64 machine,
from 13.88 s, and 3.09 s at the default threads, from 4.30 s. In the jobs of
`2026-12-28-vp9-jobs.md`, the credits search went from 1.85 times ffmpeg's wall time to 0.99 there
and from 1.18 to 0.83 on aarch64, and the decode from 1.65 to 1.17 and from 1.17 to 0.90. The
transcode went from 1.07 to 0.98 on x86-64, and from 1.34 to 1.10 on aarch64. So the decode on
x86-64 and the transcode on aarch64 are still slower than ffmpeg's.

## Method

The film, the machines and ffmpeg are those of the two pages before (`2026-12-28-vp9-cpu-speed.md`,
`2026-12-28-vp9-cpu-in-place.md`): 720 frames at 1920x818 and 8 bits, on aarch64 with 16 cores
under other load (6 to 15 while the jobs ran) and on x86-64 with 4 cores, SSE4.2 at most, idle.
The jobs are `bench/compare.py`'s, medians of three runs on x86-64 and of seven on aarch64 (eleven
for the transcode), Pieria's and ffmpeg's in turns, with `--api cpu` in builds changed to allow it
for VP9. Steps on aarch64 are given in instructions, which the other load doesn't change.

## The jobs

Wall time, then processor time in brackets, then peak memory.

| Machine | Job | Before | After | ffmpeg | Ratio before | Ratio after |
|---|---|---|---|---|---:|---:|
| x86-64 | credits search | 4.33 s (15.8), 69 MiB | 2.32 s (8.5), 59 MiB | 2.35 s (7.0), 86 MiB | 1.85 | 0.99 |
| x86-64 | decode | 4.35 s (15.7), 66 MiB | 3.09 s (11.8), 64 MiB | 2.65 s (8.4), 126 MiB | 1.65 | 1.17 |
| x86-64 | transcode | 12.22 s (47.8), 147 MiB | 11.15 s (43.7), 148 MiB | 11.40 s (43.5), 311 MiB | 1.07 | 0.98 |
| aarch64 | credits search | 0.89 s (4.9), 78 MiB | 0.63 s (2.9), 84 MiB | 0.75 s (2.8), 85 MiB | 1.18 | 0.83 |
| aarch64 | decode | 0.89 s (4.9), 81 MiB | 0.68 s (3.7), 74 MiB | 0.76 s (2.9), 129 MiB | 1.17 | 0.90 |
| aarch64 | transcode | 1.84 s (15.1), 158 MiB | 1.43 s (13.7), 162 MiB | 1.31 s (15.0), 452 MiB | 1.34 | 1.10 |

Each side's ratio is against ffmpeg's runs between its own. ffmpeg's transcode on aarch64 moved
from 1.31 to 1.44 s with the other load, and a set of seven runs gave a ratio of 1.01.

Every decoded sample is ffmpeg's, and the black seconds found are those found before.

**A file that names its colour matrix.** The film's container names none, so its credits search
needs the luma alone. With `bt709` named the chroma counts, and the search takes 3.08 s on x86-64,
from 4.54 s: 1.31 times ffmpeg's. It finds the 9 black seconds it found before; ffmpeg finds 8.

**A stream whose probabilities adapt** after each frame can't have its symbols read on the workers.
One made for this (20 s of the same film, libvpx with `-frame-parallel 0` and four tile columns)
takes 1.88 s to search and 2.60 s to decode on x86-64, from 3.10 and 3.08 s: 0.89 and 1.18 times
ffmpeg's 2.10 and 2.21 s. On aarch64 it takes 0.53 and 0.61 times ffmpeg's 1.0 s.

## Why the credits search was the slowest

It was the decoder's own time: 3.6 of the 4 cores were busy, on 15.8 s of work. Its ratio was
above the decode's because ffmpeg's search writes no pictures, and Pieria made each one whole and
wrote it out as NV12 to look at one a second. It now writes out only those it looks at, and leaves
the chroma out where the shares don't need it. That took 0.9 s of the 2.0 s off; the rest is the
decoder's.

## Each step of the decoder

One thread, then the default threads, on x86-64; thousand millions of instructions on one thread
on aarch64. Steps without a figure for x86-64 were measured there with the next one.

| Step | x86-64, 1 thread | x86-64, default | aarch64 |
|---|---:|---:|---:|
| Before | 13.88 s | 4.30 s | 79.9 |
| The 8-bit loop filter in bytes, two edges of eight lines at once | 11.89 s | 3.87 s | 63.3 |
| Interpolation down a column joins each row once | 11.68 s | 3.81 s | 58.5 |
| Intra prediction from one run of averages | | | 56.1 |
| Coefficient contexts kept zero past the frame | | | 53.5 |
| The filtered edges found a block at a time | 10.18 s | 3.41 s | 51.1 |
| Symbols read on the workers, a row at a time | 10.37 s | 3.20 s | 53.2 |
| Coefficients read from one table of places | 10.05 s | 3.09 s | 50.9 |

- **The loop filter in bytes** gained 1 % when it was tried before (`2026-12-28-vp9-cpu-in-place.md`)
  with only the masks and the narrow filter in bytes. The filters of eight and sixteen samples now
  widen only their sums, and two edges that needn't be neighbours of one size and level go at once.
- **Symbols on the workers.** The calling thread read every frame's symbols, on threads of its own
  for the tile columns, and on four cores the workers left those too little time: cores stood idle
  while the next frame waited to be read. Where the probabilities don't adapt and there are no
  segments, a worker now reads a frame a row of superblocks behind the frame before. It costs 2 %
  on one thread and takes 6 % off the wall time on four cores.
- **Coefficients.** The last step takes 4 % fewer instructions on aarch64 in the same time.

## Threads

The default is one worker more than the processors, at most 8, from 6. On aarch64, before the last
step, 6, 8, 9, 10 and 12 workers took 0.77, 0.66, 0.63, 0.60 and 0.55 s, in 58, 71, 77, 83 and
95 MB; ffmpeg took 0.75 s in 81 MB. Eight leaves some room below ffmpeg's memory.

## Tried and left out

- **Large transforms compiled apart** for coefficients in the first eight rows and columns alone:
  nothing on x86-64, 0.6 % fewer cycles on aarch64.
- **A coefficient's sign without a branch,** and **coefficients written straight onto the tape:**
  nothing on x86-64, and on aarch64 no more than the noise of the measurement.
- **The range's shift from a table** on x86-64, which has no quick count of leading zeros here:
  0.6 %, too little for a second way of doing it.
- **Reading and reconstructing a row in one piece of work:** 3.61 s at the default threads on
  x86-64, against 3.41 s before it and 3.20 s in two pieces.
- **Four rows read ahead** in place of 17: 3.28 s against 3.09 s, in 48 MB against 58 MB.
- **NV12 written without a buffer for the pairs:** nothing on x86-64.

## What is left

At the default threads on x86-64 the four cores are busy for 95 % of the time, so only less work
makes the decode quicker: it takes 11.8 s of processor time to ffmpeg's 8.4 s. A profile of one
thread there has 18 % in reading coefficients, 15 % in the loop filter, 13 % in the interpolation
kernels, 7 % in the transforms and 5 % in writing NV12, and no line of the source above 3.5 %.

The credits search still reconstructs frames that no other frame is predicted from and that it
doesn't look at, 123 of the film's 773. To leave them out, the decoder would have to be told which
pictures are wanted before it decodes them; today it is asked as each is handed on.
