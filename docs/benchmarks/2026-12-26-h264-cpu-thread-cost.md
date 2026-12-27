# What threads cost the H.264 decoder, 2026-12-26

On a 4-core x86-64 machine `pieria-h264` took 21 to 34 % more processor cycles on its default five
threads than on one, for only 2 to 4 % more instructions. The largest single part was copying: a
worker decoded in rows of its own and copied each finished one to the planes other workers read. It
now decodes in those planes ([h264-shared-planes.md](../decisions/h264-shared-planes.md)), which
takes 2 to 5 % off the decoder's cycles on five threads for two public films and 8 % for a 10-bit
stream, with the same pictures.

## Method

- **x86-64**: 4 cores without hardware threads, 1.5 MiB of second-level cache shared by all four
  and 4 MiB of last-level, reserved while a job ran, glibc build.
- **Streams**: the first 300 pictures of two public films in H.264, one 1920x1080 (film A) and one
  with a lower bit rate (film B); and 240 pictures of `testsrc2` with noise, 1920x1080, High 10, at 2.7
  Mbit/s. The jobs take a minute of film A and two of film B in parts of six seconds.
- **Two layouts.** Where the compiler puts functions moves the times by 2 to 5 %, so each version
  was built twice, with functions aligned to 32 and to 64 bytes. Figures are means of both unless they
  say otherwise.
- Cycles and instructions are the processor's own user-mode counts.

## Where the cycles went

| | Film A | Film B |
|---|---:|---:|
| Cycles, 1 to 5 threads | 12.1 to 14.7 G | 7.5 to 10.1 G |
| Instructions | +2.4 % | +3.5 % |
| Cycles waiting for loads from the second-level cache | 0.43 to 0.75 G | 0.70 to 1.26 G |
| from the last-level cache | 0.01 to 0.30 G | 0.01 to 0.23 G |
| from memory | 0.87 to 1.28 G | 0.57 to 1.08 G |
| Moving rows down in a worker's window, and copying motion | +4.9 % | +8.2 % |
| Copying finished rows to the shared planes | +3.1 % | +4.6 % |

The last two rows are parts of one thread's time, from a sampling profile. The rest is spread
thinly over every function: four cores share the second-level cache.

Waking threads isn't a cause: 300 pictures took about 1,350 voluntary switches, and the system 0.08 s
of 5.3.

## The decoder alone

Cycles, in G, before and after:

| | Threads | Before | After | |
|---|---:|---:|---:|---:|
| Film A | 1 | 12.13 | 12.35 | +1.8 % |
| Film A | 5 | 14.72 | 14.44 | -1.9 % |
| Film B | 1 | 7.55 | 7.64 | +1.1 % |
| Film B | 5 | 10.11 | 9.64 | -4.6 % |
| 10 bits | 1 | 6.65 | 6.70 | +0.8 % |
| 10 bits | 5 | 10.99 | 10.06 | -8.5 % |

One thread runs 0.1 to 0.2 % fewer instructions. Its cycles are lower with one layout and higher with
the other (film A 12.07 and 12.62), so the difference is the layout's. Peak memory on
five threads is within 2 MiB, and 4 MiB lower at 10 bits.

## Whole jobs

`pieria transcode` to H.264 and ffmpeg 9.1 with libx264 `veryfast`, at target rates set so that both
write about the same number of bits. The builds as they ship, wall and processor time in seconds, medians
of two rounds and of four for film A at its own size:

| Job | Before | After | ffmpeg | After, against ffmpeg |
|---|---:|---:|---:|---:|
| Film A to 720 rows | 19.77, 78.1 | 19.48, 76.9 | 19.26, 74.7 | +1.1 % |
| Film A, 1080 rows | 31.38, 124.2 | 31.02, 122.9 | 31.87, 123.6 | -2.7 % |
| Film B to 720 rows | 44.06, 174.0 | 43.55, 172.1 | 48.94, 189.6 | -11.0 % |

One of the four rounds of film A at 1080 rows took 33.24 s after the change, with no more processor
time than the others.

Peak memory is within 5 MiB of what it was in every job, at 128 to 205 MiB; ffmpeg's is 302 to 469.

The two aligned layouts, wall time in seconds, the means of two rounds for film A and one for film B:

| Job | 32 bytes, before | after | 64 bytes, before | after | Mean |
|---|---:|---:|---:|---:|---:|
| Film A to 720 rows | 19.94 | 19.70 | 19.80 | 19.36 | -1.7 % |
| Film A, 1080 rows | 31.59 | 31.83 | 31.90 | 31.05 | -1.0 % |
| Film B to 720 rows | 44.46 | 45.17 | 44.78 | 43.83 | -0.3 % |

With 32 bytes two of the jobs got slower, because of the encoder, whose code is the same. Processor time
by thread says so:

| Job, layout | Decoding, before | after | Encoding, before | after |
|---|---:|---:|---:|---:|
| Film A to 720 rows, 32 | 22.10 s | 19.90 s | 51.28 s | 52.60 s |
| Film A to 720 rows, 64 | 20.98 s | 20.37 s | 52.03 s | 50.72 s |
| Film B to 720 rows, 32 | 33.87 s | 31.33 s | 128.03 s | 131.50 s |
| Film B to 720 rows, 64 | 33.01 s | 31.71 s | 130.25 s | 126.71 s |

Decoding takes 3 to 10 % less in every pair; encoding moves by 2.5 to 2.7 % either way with the layout.

## Tried and left out

- **The grids of neighbouring macroblocks kept for four rows only**, not the picture: 1.7 to 2.6 % more
  cycles on five threads.
- **Asking for the reference's samples 64 or 128 bytes ahead of each block**: 0.6 to 1.3 % more.
- **Three, four or six workers in whole jobs**, not five: within 0.5 % of each other in all three
  jobs, one binary. Three take 10 to 14 MiB less than five. The default stays, as five are faster
  where the decoder runs alone ([threads.md](../decisions/threads.md)).
- **Letting a window go of its rows less often**, three or five at a time, not two, in place of this
  change: 1.3 to 1.9 % more on five threads.
