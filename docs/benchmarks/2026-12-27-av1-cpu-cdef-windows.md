# AV1 decoding on the processor, CDEF's windows and NEON lanes, 2026-12-27

`pieria-av1dec` before and after six steps, against ffmpeg's AV1 decoding (which is dav1d),
on the two machines and the two streams of `2026-12-27-av1-cpu-motion-and-neon.md`, whose
decoder is "before" here. That note left the 8-bit stream, seven of ten of whose 8x8 blocks
go through CDEF, at 1.38 times ffmpeg's wall time on x86-64 and 1.24 times on aarch64.

What changed:

1. **CDEF copies the blocks that lie 64 samples across at once.** It copied each 8x8 block
   with the samples around it, carried two columns over from the block before, filtered into
   an array and copied that to the plane. Now 64 samples across of a line go into a window
   whose rows lie a fixed distance apart, with two rows and two samples around them; a block's
   direction is found and its samples are filtered from there, and the byte filter writes its
   rows to the plane. Only the parts of a window that its filtered blocks reach are copied.
   The taps' places are worked out once a frame.
2. **The costs of a direction's lines weighed in 16 bits** on x86-64: two multiplications of
   16 bits by factors whose product is the weight, in place of one of 32 bits.
3. **Luma filtered across and down sixteen samples at a time.** Where a 64x64 block chose no
   primary strength for luma, all its blocks take the secondary taps of direction 0: the two
   samples either side of each, across and down. A sample's difference from the one after it
   is that one's from it with the other sign, so each is worked out once, in bytes. More than
   half of the 8-bit stream's filtered blocks are such.
4. **The inverse transforms on NEON lanes**, the two lane types that x86-64 had in SSE4.1.
5. **A frame handed on written past the caches** on x86-64, a register at a time.
6. **A row of a block of 16-bit samples written in one piece.** Step 1 had left it to a loop
   over samples whose count the compiler didn't know.

Steps 2 and 5 change what x86-64 runs, step 4 what aarch64 runs, the others both.

## Method

The streams, the commands and the machines are those of the note named above: 720 frames of
1920 samples across at 10 bits and at 8, `pieria gpu-decode IN -o /dev/null --api cpu` at its
default thread count against `ffmpeg -i IN -map 0:v:0 -f rawvideo /dev/null`, by turns, the
least wall time, the least processor time and the largest peak memory of the runs. On x86-64
both decoders give the same bytes for both streams; on aarch64 the checksum of every frame is
the one from before the steps.

The steps were timed one by one on 2026-12-27, and the tables of results come from runs of
the last build early on 2026-12-28.

- **x86-64:** low-power, four cores, SSE4.2 and no AVX, a glibc build, load average below 1,
  three runs each.
- **aarch64:** desktop-class, sixteen cores, seven runs each, with other work on the machine
  at a load average of 8 to 16.

## Results

x86-64, wall time, processor time and peak memory:

| | Before | After | ffmpeg |
|---|---|---|---|
| 10 bits | 3.58 s, 13.04 s, 101 MiB | 3.36 s, 12.41 s, 100 MiB | 3.59 s, 10.05 s, 188 MiB |
| 8 bits | 4.81 s, 17.42 s, 63 MiB | 4.20 s, 15.49 s, 64 MiB | 3.45 s, 10.68 s, 125 MiB |

aarch64:

| | Before | After | ffmpeg |
|---|---|---|---|
| 10 bits | 0.55 s, 3.28 s, 148 MiB | 0.54 s, 3.20 s, 144 MiB | 0.57 s, 2.71 s, 178 MiB |
| 8 bits | 0.63 s, 4.86 s, 84 MiB | 0.54 s, 4.14 s, 87 MiB | 0.50 s, 3.36 s, 110 MiB |

Twenty more runs of the 10-bit stream, timed to the millisecond, gave 0.551 s before and
0.544 s after at the least, and 0.556 s and 0.548 s in the middle.

aarch64 on one thread, the processor's cycles and instructions: Pieria through a program that
pushes each unit to the decoder and drops the frames, ffmpeg with `-threads 1`, the least of
three runs each:

| | Before | After | ffmpeg |
|---|---|---|---|
| 10 bits | 10.08 G, 48.9 G | 9.84 G, 46.5 G | 7.06 G, 22.8 G |
| 8 bits | 16.74 G, 95.5 G | 13.89 G, 76.5 G | 9.04 G, 39.6 G |

## Each step

On x86-64, the wall time of the build before a step and of the one after it, by turns:

| Step | 8 bits | 10 bits |
|---|---|---|
| A window for 64 samples, written in place | 4.80 s to 4.45 s | 3.58 s to 3.65 s |
| The costs in 16 bits, fewer rows copied | 4.48 s to 4.42 s | 3.66 s to 3.63 s |
| Two windows a plane, only the parts filtered | 4.46 s to 4.38 s | 3.65 s to 3.57 s |
| Luma across and down | 4.43 s to 4.25 s | 3.59 s to 3.61 s |
| Frames past the caches | 4.29 s to 4.20 s | 3.63 s to 3.43 s |
| Rows of 16-bit blocks in one piece | 4.20 s to 4.20 s | 3.42 s to 3.36 s |

The first row's windows were one for every 64 samples of a line, kept from one line to the
next. The 10-bit stream, few of whose blocks are filtered, took longer with them: it copied
whole windows for a block or two. The third row took that back.

On aarch64, one thread, the cycles of the build before a step and of the one after it:

| Step | 8 bits | 10 bits |
|---|---|---|
| The windows | 16.68 G to 16.15 G | 10.41 G to 10.68 G |
| Luma across and down | 15.72 G to 15.33 G | |
| The transforms' lanes | 15.94 G to 14.48 G | 10.32 G to 10.03 G |
| Rows of 16-bit blocks in one piece | | 9.75 G to 9.43 G |

The windows cost the 10-bit stream 2 to 3 % of its cycles on aarch64, and as much of its
wall time at the default thread count, 0.550 s to 0.565 s over twenty runs. With them a
block of 16-bit samples went to the plane a sample at a time: the last step writes its rows
whole again.

CDEF on aarch64 now takes some 2,300 instructions for an 8x8 block with its chroma, where it
took 3,100.

## Where the time goes now

x86-64 at the default thread count, by stopping the 8-bit decode in a debugger 230 times: of
453 threads found at work,

| | |
|---|---|
| CDEF's filters, costs and copies | 19 % |
| The function that runs the filters' steps, which holds CDEF's loop over blocks | 10 % |
| Inverse transforms | 15 % |
| Reading symbols | 10 % |
| Interpolation filters | 9 % |
| Loop filter | 9 % |
| Other inter prediction | 8 % |
| Loop restoration | 7 % |
| Painting blocks, intra prediction | 4 % |
| The decoder's work between the stages | 4 % |
| Coefficients | 3 % |
| Writing frames out | 1 % |

Within CDEF the byte filter of luma blocks with both strengths has most samples, then the
costs of the directions, the filter of chroma blocks and the one across and down.

aarch64, one thread, the 8-bit stream, by samples of the program counter: CDEF 30 %, the
inverse transforms 14 %, the interpolation filters 13 %, other inter prediction 8 %, the loop
filter 7 %, intra prediction, symbols, loop restoration and reading blocks 4 to 5 % each.

## Tried and left out

- **A window for every 64 samples of a line, kept between lines,** with the rows above taken
  from the window's own last rows: the first row of the table above. The 10-bit stream went
  from 3.58 s to 3.65 s on x86-64.
- **The transforms' bit reversal looked up in a table:** 15.95 G cycles to 16.03 G on aarch64.
- **A rounding multiplication for the NEON lanes' scaling,** one instruction for five: 14.34 G
  cycles to 14.35 G.
- **The residual added to rows of 8 or 4 samples without the copy to an array:** 13.96 G
  cycles to 13.98 G, and as many instructions.
- **A shorter way to the byte filters for blocks inside the frame,** past the function that
  also serves the frame's edges: 14.36 G cycles to 14.30 G on aarch64, 4.20 s to 4.22 s on
  x86-64.

## What this says

The 10-bit stream meets the rule on both machines with room: 0.94 of ffmpeg's wall time on
x86-64, where it was 1.00 in these runs, and 0.95 on aarch64, where it was 0.96, in 53 % and
81 % of its memory.

The 8-bit stream doesn't yet: 1.22 times ffmpeg's wall time on x86-64, down from 1.39, and
1.08 times on aarch64, down from 1.26. Memory is within ffmpeg's on both.

No stage holds the difference any more. The processor time is 1.45 times ffmpeg's on x86-64
and 1.23 times on aarch64, and CDEF, the largest stage, is a quarter to a third of it. Its
byte filters run some thirteen instructions for a tap of sixteen samples on x86-64, which is
what their arithmetic takes there, and a shorter way to them changed nothing. What is left
is spread over the transforms, the symbols, the interpolation and loop filters and loop
restoration, each a tenth of the time or so.
