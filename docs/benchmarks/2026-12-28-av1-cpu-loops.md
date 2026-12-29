# AV1 decoding on the processor, what the compiler made of the loops, 2026-12-28

`pieria-av1dec` before and after five steps, against ffmpeg's AV1 decoding (which is dav1d),
on the two machines and the two streams of `2026-12-27-av1-cpu-cdef-windows.md`, whose
decoder is "before" here. That note left the 8-bit stream at 1.22 times ffmpeg's wall time on
x86-64 and 1.08 times on aarch64, and found no stage that held the difference.

The steps here came from reading the machine code of the loops with the most samples, on each
machine, rather than from the stages' shares:

1. **Only the frames a credits search measures are written out.** The search decodes every
   frame and measures one a second, and the decoder wrote each as NV12 or P010 on the calling
   thread before handing it on. It now asks before each frame whether its samples are wanted,
   as the VA-API decoders ask, and hands the others on without any.
2. **The Wiener filter's whole eights by one count** on x86-64. A pass read its seven lines
   through seven slices and asked each of them at every eight numbers whether it reached so
   far. With seven places and seven lengths the loop kept most of them in memory. The loop
   over the eights that every line has is 33 instructions now, with one count.
3. **Bytes times a tap of either sign in one NEON instruction.** The interpolation of 8-bit
   samples held a tap that takes away as what it takes, and chose for each tap between adding
   a product and taking it. The compiler made the product, its negation and a choice between
   the two, with the choice's mask from memory. The bytes are now taken as signed ones, 128
   less each, which one widening multiply-add takes with a tap of either sign. A row of a
   block four or two across is stored in one piece, where a call copied it.
4. **The transforms' steps written out.** The steps of the DCTs and ADSTs of 16 points and
   more were loops over their entries, which the compiler left loops: each entry's bit
   reversal, its angle and that angle's cosine were worked out, and the cosine spread over a
   register, for every entry of every row or column of every block. A macro writes each step
   out for each entry, so that those are numbers in the code.
5. **A block's residual added to its rows in order.** Each row of eight or four samples was
   asked of the plane by its place after the second pass. The rows now come from one iterator.

Step 2 changes what x86-64 runs, step 3 what aarch64 runs, the others both.

## Method

The streams and the commands are those of the note named above: 720 frames of 1920 samples
across at 10 bits (the AV1 file of the whole comparison) and at 8, most of whose blocks go
through CDEF. Decoding is `pieria gpu-decode IN -o /dev/null --api cpu` against
`ffmpeg -i IN -map 0:v:0 -f rawvideo /dev/null`; the credits search is `pieria black-frames IN
--api cpu` against ffmpeg's `fps=1,scale=160:-2,format=gray,blackframe`; the transcode is to
H.264 at 720 lines and 3 Mbit/s in segments of 6 s, decoded and encoded on the processor,
against ffmpeg's with libx264 at `veryfast`. The 8-bit stream has no sound, so its transcode
is of the pictures alone on both sides. Pieria ran at its default thread count. The tables
give the least wall time, the least processor time and the largest peak memory of the runs,
Pieria's and ffmpeg's taken in turns.

- **x86-64:** low-power, four cores, SSE4.2 and no AVX, a glibc build, load average below 1
  when a batch began, three runs each for the results and four for the steps.
- **aarch64:** desktop-class, sixteen cores. Other work kept it at a load average of 60 to
  300 all day, so wall times there say little, and the steps were measured on one thread:
  the processor's cycles and instructions, Pieria through a program that pushes each unit
  to the decoder and drops the frames, ffmpeg with `-threads 1`, the least of three runs.

Both decoders give the same bytes for every frame of both streams on both machines, and the
credits search gives the answers it gave before.

## Results

x86-64, wall time, processor time and peak memory:

| | Job | Before | After | ffmpeg |
|---|---|---|---|---|
| 10 bits | Decode | 3.39 s, 12.36 s, 105 MiB | 3.16 s, 11.70 s, 101 MiB | 3.58 s, 10.05 s, 175 MiB |
| | Credits search | 2.97 s, 10.78 s, 109 MiB | 2.54 s, 9.35 s, 110 MiB | 2.72 s, 6.35 s, 137 MiB |
| | Transcode | 11.07 s, 43.64 s, 179 MiB | 10.96 s, 43.20 s, 177 MiB | 10.99 s, 42.26 s, 361 MiB |
| 8 bits | Decode | 4.21 s, 15.56 s, 63 MiB | 3.76 s, 13.99 s, 64 MiB | 3.45 s, 10.65 s, 114 MiB |
| | Credits search | 3.64 s, 13.52 s, 67 MiB | 3.14 s, 11.80 s, 68 MiB | 3.11 s, 9.14 s, 97 MiB |
| | Transcode | 12.86 s, 50.86 s, 136 MiB | 12.56 s, 49.72 s, 135 MiB | 14.54 s, 56.29 s, 312 MiB |

aarch64 on one thread, cycles and instructions:

| | Before | After | ffmpeg |
|---|---|---|---|
| 10 bits | 10.00 G, 46.6 G | 9.74 G, 44.7 G | 6.22 G, 21.3 G |
| 8 bits | 14.71 G, 76.5 G | 13.49 G, 67.8 G | 9.08 G, 38.8 G |

aarch64 at the default thread count, wall time, processor time and peak memory, the least
of nine runs by turns while the machine's load average was between 66 and 149. Both sides
took about twice as long as on the machine at rest, and Pieria, on more threads, lost more
by it:

| | Job | Before | After | ffmpeg |
|---|---|---|---|---|
| 10 bits | Decode | 0.85 s, 4.81 s, 159 MiB | 0.82 s, 4.68 s, 157 MiB | 0.74 s, 3.43 s, 191 MiB |
| | Credits search | 0.75 s, 4.24 s, 141 MiB | 0.77 s, 4.16 s, 147 MiB | 0.73 s, 3.11 s, 149 MiB |
| 8 bits | Decode | 1.09 s, 7.71 s, 98 MiB | 1.04 s, 6.73 s, 98 MiB | 0.90 s, 5.18 s, 110 MiB |
| | Credits search | 0.88 s, 6.42 s, 95 MiB | 0.84 s, 5.86 s, 98 MiB | 0.83 s, 4.87 s, 95 MiB |

The transcodes there, four runs each at a load average near 100: 6.21 s before and 6.50 s
after against ffmpeg's 7.30 s at 10 bits, and 6.06 s and 5.67 s against 7.66 s at 8.

## Each step

On x86-64, the wall time of the build before a step and of the one after it, by turns:

| Step | Job | 8 bits | 10 bits |
|---|---|---|---|
| Frames not wanted | credits search | 3.61 s to 3.56 s | 2.92 s to 2.75 s |
| The Wiener filter's eights | decode | 4.24 s to 3.97 s | 3.40 s to 3.24 s |
| | credits search | 3.58 s to 3.31 s | 2.79 s to 2.59 s |
| The transforms written out, rows in order | decode | 3.96 s to 3.77 s | 3.24 s to 3.20 s |
| | credits search | 3.34 s to 3.15 s | 2.60 s to 2.56 s |

Loop restoration was 12 % of the 8-bit decode's samples on one thread there and 16 % of the
10-bit one's, where it is 4 to 6 % on aarch64, whose twin the compiler vectorizes. After
step 2 it is 4 % of the 8-bit decode at the default thread count.

On aarch64, one thread, the cycles of the build before a step and of the one after it:

| Step | 8 bits | 10 bits |
|---|---|---|
| Bytes as signed ones | 14.88 G to 14.10 G | 10.14 G to 10.10 G |
| The transforms written out | 14.02 G to 13.53 G | 9.90 G to 9.82 G |
| Rows in order | 13.25 G to 13.08 G | 9.81 G to 9.76 G |

The interpolation filters were 16 % of the 8-bit stream's samples there before step 3 and
are 10 % after it.

## Where the time goes now

x86-64 at the default thread count, the 8-bit decode after step 2, by stopping it in a
debugger 534 times: of 1,073 threads found at work,

| | |
|---|---|
| CDEF | 30 % |
| Inverse transforms | 18 % |
| Interpolation filters | 9 % |
| Reading blocks, vectors and symbols | 8 % |
| Loop filter | 7 % |
| Other inter prediction | 6 % |
| Intra prediction | 4 % |
| Loop restoration | 4 % |
| Coefficients | 3 % |
| Writing frames out | 3 % |

Steps 4 and 5 came after and took 6 % of that decode's processor time.

Within CDEF on x86-64, one thread: the byte filters are about a third, finding the
directions a fifth, and the rest is spread over copying the windows, the loop over blocks,
looking blocks up in the grid and writing rows.

## Tried and left out

- **AV1 frames left where they were decoded for the scaler on the processor,** as H.264's
  and H.265's are, read a row at a time. The transcode on x86-64 went from 11.12 s to 11.09 s
  at 10 bits and from 12.93 s to 12.95 s at 8, with 5 MiB less memory at 10 bits.
- **The copy of a short slice kept out of line on x86-64,** as it is on aarch64, and rows of
  four stored in one piece. The loops lost their calls and kept their numbers in registers,
  and the processor time stayed where it was: 9.55 s to 9.54 s for the 10-bit credits search,
  12.59 s to 12.55 s for the 8-bit one.
- **The transforms' bit reversal read from a table** worked out when the crate is built,
  with the steps still loops: 15.24 G cycles to 15.29 G on aarch64. Step 4 took its place.

## What this says

On x86-64 the 10-bit stream, which is the whole comparison's file, meets the rule in all
three jobs: 0.88 of ffmpeg's wall time to decode, 0.93 for the credits search, where it was
1.09, and 1.00 for the transcode, where it was 1.01, by 0.03 s, which is what the runs differ
by. Memory is within ffmpeg's in every row.

The 8-bit stream doesn't yet: 1.09 times ffmpeg's wall time to decode, down from 1.22, and
1.01 times for the credits search, down from 1.17. Its transcode takes 0.86 of ffmpeg's.

On aarch64 the decoder runs 8 % fewer cycles on the 8-bit stream and 3 % fewer on the 10-bit
one, on one thread. Whether its rows meet the rule can't be told from this day's wall times:
at rest the note before this one had the 10-bit decode at 0.95 of ffmpeg's and the 8-bit one
at 1.08, and under the load of this day both are over it. They have to be timed again on the
machine at rest. The credits search of the 8-bit stream held 98 MiB at most there against
ffmpeg's 95, under that load; before the steps it held 95.

The processor time is still 1.3 times ffmpeg's on x86-64 for the 8-bit decode, and 1.5 times
on one thread on aarch64. Three of these steps were found the same way, and it hasn't run
dry: a loop with many samples whose machine code does more than its arithmetic asks. What
was seen and not done: CDEF's loop over blocks and its lookups, outside its filters; the 16-bit interpolation down the columns on x86-64, which
keeps its older rows in memory; and the loop that feeds a transform its coefficients.
