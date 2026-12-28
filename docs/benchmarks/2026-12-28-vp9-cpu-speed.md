# VP9 on the processor: vector kernels and a closer wavefront, 2026-12-28

The loop filter, the inverse transforms and the interpolation filters of `pieria-vp9` now run
on NEON and SSE4.1 lanes, and a frame follows the frame it is predicted from a row of
superblocks closer. On a 1080p-class film that takes a third off its time on one thread and
about 40 % off at the default threads, on both machines. It is still about three times
ffmpeg's time, so the speed half of the rule for taking a job over isn't met
(`docs/decisions/speed-and-memory.md`); its peak memory is under ffmpeg's at the default
threads on both, and on one thread on x86-64.

## Method

As `2026-12-28-vp9-cpu-decoder.md`: the same film of 720 frames at 1920x818 and 8 bits, the
same two machines (aarch64 with 16 cores, under other load; x86-64 with 4 cores and SSE4.2 at
most, idle), ffmpeg writing no picture, Pieria handing every frame on as NV12. Wall time,
processor time in brackets, peak resident memory.

## Before and after

| | 1 thread, before | 1 thread, after | ffmpeg, 1 thread | default, before | default, after | ffmpeg, default |
|---|---|---|---|---|---|---|
| aarch64 | 10.69 s, 40 MB | 7.46 s, 39 MB | 2.46 s, 33 MB | 3.20 s (10.88 s), 65 MB | 1.86 s (7.95 s), 68 MB | 0.75 s (2.70 s), 76 MB |
| x86-64 | 35.80 s, 30 MB | 22.87 s, 30 MB | 6.17 s, 73 MB | 12.50 s (37.86 s), 66 MB | 7.13 s (24.53 s), 69 MB | 2.35 s (6.84 s), 82 MB |

## Each step, on one thread

| Step | aarch64 | x86-64 |
|---|---|---|
| Before | 10.69 s | 35.80 s |
| Loop filter on lanes of 16 bits | 8.35 s | 26.93 s |
| Transforms on lanes of 16 bits, interpolation on lanes | 7.51 s | 23.14 s |

- **Transforms.** Lanes of four numbers of 32 bits were tried first: on x86-64 they took
  4.7 s off, 16-bit lanes with widened products about the same and with half the registers.
- **Interpolation.** Against rows the compiler vectorizes in 32 bits, the lanes take 1.3 s
  less on aarch64 (8.8 s to 7.5 s) and 3.7 s less on x86-64 (26.8 s to 23.1 s). Called a row
  at a time they were slower than the compiler's rows on x86-64 (29.9 s against 26.9 s), so
  the kernel takes a whole block.
- **Symbol reading.** Leaving the counts out where nothing adapts, the Pareto probabilities
  worked out beforehand, and the decoder's state kept beside the token loop changed the time
  by less than the runs differ (7.44 s to 7.56 s); the first and last are kept as written.
- **Handing a frame on.** Making the NV12 picture on the worker thread instead of the calling
  one changed nothing at the default threads and took 12 MB more, so it was left out.

## Threads

The calling thread reads symbols for 1.0 s of the film at the default threads and then waited
1.2 s for workers, though six of them had 13 s for 5.5 s of work: frames waited for rows of
their references. The loop filter now runs over a row of superblocks as soon as it is
reconstructed, the row's last line kept aside for the row below to be predicted from, so the
row above is final one row sooner. Wall time by workers on aarch64, before and after: 3 give
2.49 s and 2.43 s, 4 give 2.30 s and 2.11 s, 6 give 2.24 s and 1.86 s, 8 give 1.81 s after.

## Where the rest of the time is

On one thread on aarch64, by samples of the 7.5 s: reading symbols about 1.7 s, of which the
coefficient tokens 1.2 s; interpolation 1.4 s; the loop filter 1.4 s; copies 0.7 s (each final
row copied out, the rows held moved up, the NV12 picture); the transforms 0.7 s; the rest in
walking blocks and intra prediction. ffmpeg decodes the whole film in 2.5 s.

- Reading tokens is the largest single part, and three changes to it measured nothing: what
  it needs isn't known yet.
- The kernels load eight samples at a time through arrays and widen them; registers of
  sixteen bytes with multiply-accumulate, and transposes done in place, would do the same
  work in fewer instructions.
- A frame still follows its reference two rows of superblocks behind where its blocks reach
  into the row below, so six workers do four times one's work.
- A shared plane written in place would spare the copies; it needs `unsafe`
  (`docs/decisions/h264-shared-planes.md`) and wasn't tried.
