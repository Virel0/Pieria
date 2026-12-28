# VP9 on the processor: frames in place, whole rows found once, 2026-12-28

A second pass over `pieria-vp9` after its first kernels (`2026-12-28-vp9-cpu-speed.md`). A
1080p-class film now decodes in 14.10 s on one thread of the x86-64 machine, from 22.87 s,
and in 4.60 s on aarch64, from 7.46 s; at the default threads in 4.31 s and 0.88 s, from
7.13 s and 1.86 s. That is 1.8 times ffmpeg's wall time at the default threads on x86-64
and 1.2 times on aarch64, in less memory than ffmpeg on both. The speed half of the rule for
taking a job over (`docs/decisions/speed-and-memory.md`) still isn't met.

## Method

As the page before: the same film of 720 frames at 1920x818 and 8 bits, the same two machines
(aarch64 with 16 cores, under other load; x86-64 with 4 cores and SSE4.2 at most, idle),
ffmpeg writing no picture, Pieria handing every frame on as NV12. Wall time, processor time
in brackets, peak resident memory. On aarch64 the steps are also given in instructions and
cycles of the whole run on one thread, which the other load changes less than it changes
seconds; cycles are the least of three to five runs.

## Before and after

| | 1 thread, before | 1 thread, after | ffmpeg, 1 thread | default, before | default, after | ffmpeg, default |
|---|---|---|---|---|---|---|
| aarch64 | 7.46 s, 39 MB | 4.60 s, 35 to 42 MB | 2.56 s, 32 MB | 1.86 s (7.95 s), 68 MB | 0.88 s (4.77 s), 69 to 75 MB | 0.75 s (2.71 s), 76 MB |
| x86-64 | 22.87 s, 30 MB | 14.10 s, 28 MB | 6.16 s, 70 MB | 7.13 s (24.53 s), 69 MB | 4.31 s (15.3 s), 58 to 60 MB | 2.35 s (6.81 s), 82 MB |

On aarch64 ffmpeg takes 26.3 thousand million instructions and 9.3 thousand million cycles
for the film on one thread; Pieria took 108.7 and 20.7 before the loop filter step below, and
takes 79.8 and 16.7 now.

## Each step, on one thread

| Step | aarch64 | x86-64 |
|---|---|---|
| Before | 7.46 s | 22.87 s |
| Interpolation sixteen samples at a time | 7.38 s | 20.92 s |
| Transforms in registers from the coefficients to the plane | 6.67 s | 19.37 s |
| The transform's working registers sized by the block | 6.16 s | 18.02 s |
| Frames decoded in place in shared planes | 5.7 s | 16.54 s |
| The loop filter compiled apart for each filter size | 20.7 to 19.7 Gcycles | with the next |
| Each row found once when interpolating | 19.7 to 17.4 Gcycles | 14.76 s |
| No divisions in the loop filter's edge choice | the same | 14.36 s |
| A shorter way from range to range in the boolean decoder | 17.3 to 16.9 Gcycles | 14.09 s |
| A block's loop filter facts worked out once | 16.9 to 16.7 Gcycles | 14.03 s |

At the default threads the steps that count are the frames in place (1.38 s to 1.17 s on
aarch64, 5.45 s to 4.94 s on x86-64) and reading all of a frame's tile columns at once: the
first column used to be read before the other columns' threads were started (1.05 to 1.19 s
down to 0.91 to 0.97 s on aarch64; 4.40 s to 4.31 s on x86-64, where every core is busy
either way).

- **Frames in place.** A worker no longer copies a finished row of superblocks out, nor
  moves the rows it holds; and a block no longer copies its reference samples into a window
  when they cross from one row of superblocks to the next, which with separate rows was one
  block in four or more. Memory fell with the worker's own rows: 43 MB to 36 MB on one
  thread on aarch64.
- **Instructions, not arithmetic.** The interpolation kernel spent some 24 instructions a
  tap of sixteen places where three do the work: two bounds checks, and on aarch64 both
  products and a choice between them for the tap's sign. The loop filter kept its sixteen
  lanes in memory because the filter size was a number at run time. The transform cleared
  2,600 bytes for a block of 16 samples. None of these showed as a slow function: the
  processor ran five instructions a cycle through them.
- **Symbols.** Counted on aarch64: 77.4 million coefficients in 17.6 million transform
  blocks, 6.4 thousand million cycles to read the film's symbols, 59 % of that in the
  coefficient loop, about 48 cycles a coefficient for 60 to 90 instructions. The stream's
  18.8 MB allow one mispredicted branch a coefficient at most, so most of the time is each
  read waiting for the range the read before left: about 13 cycles a read, 9 or 10 after
  the step above. Working out a coefficient's neighbours beforehand and reading runs of
  zeros in a loop of their own took 0.6 % off by themselves.

## Tried and left out

- **The loop filter in bytes,** sixteen places of a horizontal edge at once where two
  blocks side by side share a size and a level: 1 % on both machines. Counted on the film,
  7.8 of 10.0 million such edges take the filter of eight samples, whose sums need 16 bits,
  so bytes spare only the masks and the narrow filter.
- **Filtering each superblock as soon as the one to its right is reconstructed,** while its
  samples are still at hand: no change on either machine.
- **Handing finished rows on by moving their buffers** in place of copying them, before the
  planes were shared: no change.
- **Zipped chunk iterators** over the eight taps' rows in the interpolation kernel: 10 %
  more instructions than indexing.

## Threads

Six workers now do 4.8 times one thread's work on aarch64 (4.60 s to 0.88 s, on 4.77 s of
processor time: threads add 4 %). The limit moved from the workers to the calling thread: of
0.88 s it reads tiles for 0.69 s, waits for a free worker for 0.12 s and hands frames on for
0.04 s, while the workers idle for 1.2 s between them. The film's four tile columns are read
at once, but they aren't equal work: of the 1.59 s all the columns take, each frame's longest
column takes 0.63 s in all, and reading the tiles takes 0.71 to 0.76 s, so the threads
started for every frame cost little beside that. A frame's symbols can't be read before
those of the frame before it, so the longest column of each frame is the floor.
More workers gain little for their
memory: 8 give 0.84 s at 87 MB, 12 give 0.79 s at 100 MB, against 0.90 s at 74 MB for six, so
the cap stays at six. On x86-64 the four cores are busy for 3.5 of every 4 seconds and the
processor time decides.

## Where the rest of the time is

On one thread on aarch64, by a timer around each part of the 4.7 s: reading symbols 1.59 s,
predicting and reconstructing 1.63 s, the loop filter 1.40 s. On x86-64, of 14.1 s: 4.05 s,
4.96 s and 4.59 s, and 0.36 s making the NV12 pictures.

- **The loop filter** is the largest part that isn't bound by the format. Its arithmetic is
  done eight lines at a time in 16 bits, with two transposes for a vertical edge, some 270
  instructions an edge of eight lines; walking a superblock's blocks to find the edges is a
  third of its time again.
- **Symbols** wait on the boolean decoder. The normalizing shift could be taken off the way
  from range to range (multiply the range before it is shifted), for one or two cycles a
  read more.
- **At the default threads on aarch64** the floor is the longest tile column of each frame,
  0.63 s of the film; only faster symbol reading lowers it.
- **The NV12 picture** is made on the calling thread, 0.04 s of its 0.88 s on aarch64 and
  0.36 s of 14.1 s on x86-64; a kernel for the interleave would halve that at most.
