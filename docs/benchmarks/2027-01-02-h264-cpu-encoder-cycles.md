# H.264 encoding on the processor in fewer cycles, 2027-01-02

`pieria-h264enc` doing the same work with less around it: bounds asked once, samples made where they
are kept, three loops the compiler built badly for x86-64. On a low-power x86-64 machine with four
cores a conversion of 24 s of interlaced 1920x1080 to 720 rows takes 104.7 G cycles where it took
109.3, and 9.73 s where it took 10.14, against ffmpeg's 9.81. Every job puts out the same bytes
as before.

## Jobs

`transcode --encoder cpu --rate-control cbr --bitrate 3M` in segments of 6 s, all on the processor,
against ffmpeg's libx264 at `-preset veryfast` with the same rate, cap and key pictures, and `bwdif`
where pictures are made whole. The three in turns on the quiet machine, glibc builds; wall time is
the median of five runs, cycles of all threads together the median of two:

| Job | ffmpeg | Before | After | Cycles before | After |
|---|---|---|---|---|---|
| 1080i to 720 rows, made whole | 9.81 s | 10.14 s | 9.73 s | 109.3 G | 104.7 G |
| 1080i to 720 rows, left woven | 8.83 s | 9.20 s | 8.82 s | 100.4 G | 96.1 G |
| 1080p to 720 rows | 8.55 s | 8.38 s | 8.01 s | 91.2 G | 87.0 G |
| Film, 1920x800 to 720 rows, 30 s | 11.75 s | 11.44 s | 10.73 s | 125.2 G | 117.5 G |

Peak memory is 159 and 161 MiB for the first job, 148 and
147, 150 and 150, and 133 and 135 for the others, against ffmpeg's 297 to 332.

Where code lies moves a build of this size by 1 to 3 %, so both versions were also built with every
function on a boundary of 32 bytes, and of 64. Cycles, medians of two runs or more:

| Job | 32, before | After | 64, before | After |
|---|---|---|---|---|
| 1080i to 720 rows, made whole | 109.5 G | 104.9 G | 109.9 G | 106.9 G |
| 1080i to 720 rows, left woven | 100.8 G | 96.6 G | 101.2 G | 98.0 G |

The build at 64 lies badly. The last two commits save no instructions: one takes a step out again
and one moves a function to another file. The three builds before and after them ran 104.5, 104.7
and 105.2 G at 32 and 103.4, 104.3 and 106.8 G at 64, in 197.6 G instructions each.

On an arm64 desktop, under other work, the film's 30 s run 168.0 G instructions where they ran 173.5,
and 45.8 G cycles where they took 46.8; peak memory is 219 to 233 MiB against 225 to 229. NEON's
kernels weren't changed.

## Every job beside ffmpeg

The same commits on the tree with the faster deinterlacing and decoding merged, built and timed again: medians
of five runs in turns with ffmpeg's, and the most memory of any run.

| Job | ffmpeg | Pieria | Of ffmpeg's time |
|---|---|---|---|
| 1080i to 720 rows, made whole | 9.81 s, 303 MiB | 9.69 s, 158 MiB | 0.99 |
| 1080i, made whole | 16.16 s, 463 MiB | 14.10 s, 228 MiB | 0.87 |
| 1080i to 720 rows, left woven | 8.87 s, 298 MiB | 8.82 s, 148 MiB | 0.99 |
| 1080p to 720 rows | 8.56 s, 298 MiB | 7.99 s, 142 MiB | 0.93 |
| Film, 1920x800 to 720 rows | 11.75 s, 332 MiB | 10.73 s, 134 MiB | 0.91 |
| Film at its size | 14.17 s, 364 MiB | 12.34 s, 154 MiB | 0.87 |
| Film in CAVLC to 720 rows | 11.36 s, 319 MiB | 10.21 s, 134 MiB | 0.90 |

All seven put out the same bytes as the build before. The film is Tears of Steel (Blender Foundation, CC BY
3.0). Decoding alone is still slower than ffmpeg's (`2027-01-02-h264-cpu-neighbours.md`); the encoder makes up
for it. None of this was timed on a desktop x86-64 machine.

## Each change

The first job at the boundary of 32 bytes, three runs of each build in turns. Instructions say what
a step saves, as runs of one build differ by less than 0.01 % in them. Cycles also move with where
the step's code came to lie, by a per cent and more either way: the second and the tenth build
were unlucky, and the ones after them have those steps too.

| Step | Instructions | Cycles |
|---|---|---|
| Before | 210.79 G | 109.86 G |
| A line's length compared once where an x86 kernel loads from it | 208.20 G | 108.32 G |
| Levels told light from their sizes, before their bits are counted | 207.46 G | 110.03 G |
| The look ahead's picture halved sixteen samples at a time | 206.14 G | 108.57 G |
| A window line's length compared once for a block of whole samples | 205.60 G | 108.39 G |
| A half plane's lines found in the window with one look | 203.38 G | 108.13 G |
| A block's last level looked for eight places at a time | 202.20 G | 106.11 G |
| Tones counted in four tables by turns | 202.12 G | 106.96 G |
| The sub-sample search's predictions made where they are kept | 202.09 G | 106.52 G |
| Six registers slid down the lines of an x86 half plane | 202.14 G | 108.88 G |
| A half plane filled where the search keeps it | 200.89 G | 107.07 G |
| Direct prediction handed on by reference | 200.67 G | 107.06 G |
| The sums across kept again for the plane half a sample both ways | 199.89 G | 106.55 G |
| Squared differences summed with SSE4.1 | 197.66 G | 104.45 G |

- **Bounds.** A kernel's loader asked whether a line holds the column and then whether it holds the
  width from there. With the end worked out once for all lines it is one comparison a line: the
  search's sum of absolute differences went from thirteen instructions a line to eight.
- **Work that settles nothing.** A macroblock with 128 levels or more had its bits counted to see
  whether raw samples would be cheaper. The sum of the levels' sizes bounds that count, and nearly
  always says no by itself.
- **Loops the compiler built badly for x86-64.** Halving a picture went sample by sample inside
  the look ahead's constructor, and sixteen at a time in a function of its own. Squared differences
  were widened to 32 bits before subtracting, four to a register; the kernel takes eight in 16-bit
  lanes and is the largest single step. aarch64 had good code for both and keeps it.
- **Copies.** A prediction of the sub-sample search was built as a value and copied once or twice
  more, 256 bytes each time; it is written into one of two blocks that change places. It saves no
  instructions, as the copies were calls with few of them, and 0.4 G cycles at either boundary
  (106.65 to 106.17 G at 64). A plane of samples at half places was cleared, filled, returned and
  moved into its cell, and is now filled in its place.
- **The half-sample kernel on x86-64.** Three planes around a macroblock took 974 ns with the
  lines' values stored and read back six at a time. With six registers sliding down the lines for
  both filtered planes they took 1,019 ns: the plane half a sample both ways has more values than
  registers. Sliding for the plane half a sample down alone, and the other's sums kept in an array
  that needs no clearing, they take 916 ns; around an 8x8 block 541 ns against 578.

## Tried and left out

- **A reference strip asked for once for all its lines in a window:** 0.03 G instructions more.
  Taken out again.
- **Half planes made only as wide as first asked for,** 16 columns and not 18, with eight more
  when a vector reaches them: 199.4 G instructions against 197.7, and 106.3 G cycles against 103.8
  at the boundary of 64. Vectors reach the two columns more often than reckoned, and adding them
  costs a call with its lines gathered again. Taken out again.
- **Not built,** as the samples bounded each under 0.3 G: the sums across shared between the plane
  half a sample across and the one both ways; the transformed differences of P_Skip's prediction
  left out where plain ones already rule it out; the instruction set looked up once a macroblock.

What is left is spread thin. The sub-sample search is still the largest part, its transformed
differences and its planes a twelfth of the job together, and neither has work left over that the
samples show.

## How it was checked

- **Bytes.** On x86-64 the build before, the one after and the one after at the boundary of 64 wrote
  the same files for 14 jobs: the four above, 1080i at its own size and a small film, at a bit rate
  with and without a cap and at constant quantisers, and on one, two and three processors as
  well as four. On arm64 the film's six files are the same.
- **Tests.** The crate's stored streams are unchanged on both architectures; the x86-64 kernels
  were run against their twins under emulation and under Miri with SSE4.1 allowed. The bound on
  the levels' bits, the last level's place and the new kernel have tests of their own.
- **Fuzzing.** `h264_encode` for five minutes, 12,796 runs, and `h264enc_simd` for 150 s, 11.1
  million runs, on arm64, without a finding. The x86-64 kernels aren't fuzzed there.
