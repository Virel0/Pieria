# H.264 decoding on the processor: counting instructions, and inter prediction's rows, 2026-12-18

Three steps on `pieria-h264`'s inter prediction (`docs/decisions/h264-cpu-decoder.md`) in one
pull request, found by counting instructions and giving the same pictures as `main`:

- **A predicted block written with its lines taken a stride at a time:** the plane is cut once
  at the block's first sample and each line taken from what is left, the predictions' rows are
  arrays, and each case's loop (copy, average, weights) is compiled in place. Before, every
  line added its place up, checked it against the plane's length, fetched each prediction's
  row through a checked range and ran through a function pointer.
- **A block at a whole-sample vector copied the same way** from a reference plane held whole,
  after one check that the block lies inside it.
- **A macroblock that moves as one found by rows:** four rows of four vectors and two rows of
  two references compared as slices, where sixteen blocks were looked up one by one.

## Method

The five streams of `2026-12-16-h264-cpu-pass3.md`, made the same way locally and not committed.
Pieria ran as `pieria decode IN -o /dev/null`, ffmpeg as
`ffmpeg -i IN -f rawvideo -pix_fmt yuv420p -y /dev/null`, each on one thread and at its default.
"Before" is `main` at c883978.

- x86-64, 4 cores without hardware threads (SSE4.2 at most), ffmpeg 9.1, otherwise idle, static
  musl build (SSE2). Instructions, cycles and misses come from the kernel's counters, user mode,
  read by a small launcher around each command (not committed). Times are means over three
  fresh copies of each binary, two rounds each after one not counted, as two copies of one
  binary differ by up to 4 % there.
- x86-64, 16 threads, ffmpeg 9.1, otherwise idle: medians of five rounds after one not counted.
  That machine doesn't let a user read the counters.

Instruction counts repeat to five digits from run to run (18.294 G twice for one binary), so a
step of a fraction of a percent shows at once, where the times need many runs.

## Where the instructions go

One thread on the 4-core machine, `main`:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| Pieria, instructions | 18.29 G | 57.12 G | 25.21 G | 59.66 G | 38.08 G |
| ffmpeg, instructions | 5.93 G | 22.58 G | 8.20 G | 23.88 G | 12.57 G |
| Pieria, cycles (instructions a cycle) | 8.64 G (2.12) | 27.26 G (2.10) | 11.22 G (2.25) | 28.18 G (2.12) | 17.48 G (2.18) |
| ffmpeg, cycles (instructions a cycle) | 4.22 G (1.41) | 15.28 G (1.48) | 6.15 G (1.33) | 15.56 G (1.53) | 8.16 G (1.54) |
| Pieria, branch misses | 32.9 M | 150.3 M | 33.4 M | 158.1 M | 72.4 M |
| ffmpeg, branch misses | 26.1 M | 124.1 M | 29.1 M | 140.9 M | 64.9 M |

Pieria runs 2.5 to 3.1 times ffmpeg's instructions and already more of them a cycle; its branch
and cache misses are near ffmpeg's. The gap is instruction count, in every part.

A sample every million instructions (the counter's overflow as a signal, in a build with symbols
that also held the vertical-edge filter waiting in another pull request) put them, by the
function not inlined:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| CABAC residual blocks | 2 % | 29 % | 15 % | 43 % | 4 % |
| CAVLC residual blocks | 19 % | | | | 32 % |
| Other macroblock syntax | 3 % | 12 % | 10 % | 7 % | 3 % |
| Inter prediction (interpolate, write) | 30 % | 19 % | 36 % | 6 % | 18 % |
| Vectors, direct prediction | 11 % | 8 % | 16 % | 4 % | 6 % |
| Deblocking | 19 % | 14 % | 13 % | 11 % | 12 % |
| Reconstruction (intra, transforms) | 9 % | 13 % | 5 % | 12 % | 16 % |

On the clean stream, writing predictions took 13 % of all instructions and whole-sample copies
about 7 %: within them, most went to finding each line (range checks, iterator steps), not to
the samples.

## The change

One thread on the 4-core machine, instructions and cycles from one run each:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| instructions before | 18.29 G | 57.12 G | 25.21 G | 59.66 G | 38.08 G |
| instructions after | 17.25 G | 55.55 G | 22.02 G | 59.38 G | 37.40 G |
| | -5.7 % | -2.7 % | -12.6 % | -0.5 % | -1.8 % |
| cycles before | 8.65 G | 27.23 G | 11.24 G | 28.16 G | 17.50 G |
| cycles after | 8.08 G | 26.71 G | 10.32 G | 28.45 G | 16.54 G |

Of the clean stream's 12.6 %, the lines of written blocks gave 6.1 % and the other two steps
6.5 % together (720p: 3.3 % and 2.4 %).

Wall time (processor time in brackets), peak memory:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,997 ms (2,968), 17.3 MiB | 9,828 ms (9,765), 34.1 MiB | 3,995 ms (3,963), 33.0 MiB | 9,897 ms (9,847), 34.5 MiB | 6,029 ms (5,993), 29.5 MiB |
| after, 1 thread | 2,860 ms (2,837), 17.2 MiB | 9,464 ms (9,407), 33.9 MiB | 3,652 ms (3,620), 33.6 MiB | 9,902 ms (9,850), 34.1 MiB | 5,858 ms (5,822), 30.3 MiB |
| ffmpeg, `-threads 1` | 1,283 ms (1,515), 76.1 MiB | 4,888 ms (5,330), 95.9 MiB | 1,677 ms (2,210), 89.4 MiB | 5,180 ms (5,465), 96.3 MiB | 2,693 ms (2,970), 96.8 MiB |
| before, default | 905 ms (3,490), 34.0 MiB | 2,877 ms (11,203), 64.9 MiB | 1,283 ms (4,928), 66.0 MiB | 2,783 ms (10,825), 69.6 MiB | 1,729 ms (6,742), 53.4 MiB |
| after, default | 864 ms (3,333), 32.2 MiB | 2,782 ms (10,840), 64.9 MiB | 1,182 ms (4,565), 66.1 MiB | 2,783 ms (10,837), 69.5 MiB | 1,686 ms (6,577), 53.5 MiB |
| ffmpeg, default | 539 ms (1,735), 102.3 MiB | 1,657 ms (5,815), 153.8 MiB | 769 ms (2,600), 153.2 MiB | 1,681 ms (5,755), 144.7 MiB | 943 ms (3,220), 124.0 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 847 ms (840), 17.2 MiB | 3,168 ms (3,160), 33.7 MiB | 1,125 ms (1,120), 33.0 MiB | 3,522 ms (3,510), 34.1 MiB | 1,794 ms (1,780), 29.4 MiB |
| after, 1 thread | 821 ms (810), 17.2 MiB | 3,137 ms (3,120), 33.7 MiB | 1,036 ms (1,030), 33.0 MiB | 3,529 ms (3,520), 34.1 MiB | 1,789 ms (1,780), 29.5 MiB |
| ffmpeg, `-threads 1` | 386 ms (420), 52.7 MiB | 2,075 ms (2,170), 97.3 MiB | 584 ms (660), 90.9 MiB | 2,467 ms (2,540), 100.0 MiB | 921 ms (980), 98.2 MiB |
| before, default | 132 ms (1,530), 66.3 MiB | 424 ms (5,120), 145.2 MiB | 218 ms (1,970), 134.1 MiB | 583 ms (4,680), 144.7 MiB | 240 ms (3,210), 109.8 MiB |
| after, default | 128 ms (1,480), 66.0 MiB | 418 ms (5,050), 138.3 MiB | 207 ms (1,820), 134.0 MiB | 585 ms (4,720), 143.8 MiB | 239 ms (3,190), 102.2 MiB |
| ffmpeg, default | 82 ms (790), 158.5 MiB | 297 ms (3,190), 273.9 MiB | 147 ms (1,300), 251.3 MiB | 361 ms (3,110), 228.4 MiB | 149 ms (1,600), 217.0 MiB |

The clean stream gains 8 to 9 % on one thread and 5 to 8 % at the default on both machines, 720p
3 to 5 %; the MBAFF stream, a tenth of whose time is inter prediction, doesn't move. Every
stream's frames were checked equal to `main`'s on both machines at 1 and default threads.

The speed rule still isn't met: at both programs' defaults Pieria takes 1.4 to 1.6 times
ffmpeg's wall time on the 16-thread machine and 1.5 to 1.8 times on the 4-core one. Its peak
memory is below ffmpeg's.

## Tried and left out

Each against `main`, same pictures:

- **The written block's lines from chained chunk iterators** (`chunks_mut` of the plane zipped
  with `chunks` of each prediction): 0.4 % fewer instructions on the clean stream, 0.2 % more
  on 720p. Each step of such an iterator takes a minimum and a check, and their zip a division
  for its length.
- **CABAC's renormalising shift from tables** (the LPS entry holding its shift and its range
  shifted, the MPS shifting by whether its range is below 256), which takes the leading-zero
  count off each bin's chain: 3.4 % more instructions on 1080p High and no change in time on
  either machine.
- **A branch on the least probable symbol** in place of the selects: 3.4 % slower on 1080p High
  on the 16-thread machine.
- **`coded_block_flag`'s neighbours gathered once a macroblock:** 0.4 % fewer instructions on
  1080p High and 0.9 % on MBAFF, with no change in time measured: left for a pull request with
  other steps on the residual blocks' set-up.

In the residual blocks the bins themselves take most of the instructions: 1080p High holds
16.1 million blocks, 10.1 million of them coded, with 34.1 million coefficients, and 147 million
of its 266 million residual bins are significance flags, at 38 instructions each.
