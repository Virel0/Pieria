# H.264 decoding on the processor: predictions written straight to the picture, 2026-12-19

Inter prediction in the processor's H.264 decoding (`docs/decisions/h264-cpu-decoder.md`)
after `2026-12-19-h264-cpu-prediction-blocks.md`, found with the same instruction profile and
giving the same pictures. Inter prediction (the filters, fetching a block's reference samples,
writing the block) was 28 % of the 720p stream's instructions, 18 % of the 1080p High
stream's, 27 % of the clean 1080p stream's, 7 % of the MBAFF stream's and 18 % of the field
stream's.

**It lowers instructions, not wall time.** The five streams run 0.6 to 3.7 % fewer
instructions; wall time is within 1.1 % of `main`'s either way on both machines, and the clean
1080p stream is 1.0 % slower on one thread on the 4-core machine (eight fresh copies of each
binary, below).

- **The filters between a source and a sink.** Each filter's arithmetic (the 6-tap filter
  along a row, down six rows, the centre samples, chroma's bilinear filter) is kept once for
  SSE2 and once for NEON, a row at a time: it asks for each row's samples and hands each row
  of results on. The kernels as they were run it from a prediction's source to a prediction,
  each row checked against the data's length as before.
- **From the reference's rows to the picture's** (`simd::luma_to`, `simd::chroma_to`). A
  square block with no weights is filtered from a window over the reference plane
  (`Window::over`, which `docs/decisions/simd.md` allows since 2026-12-19) to a window of the
  picture's plane: both checked once, no row checked after, and no prediction held between.
  The windows are as wide as the filters load (16 or 24 samples of a row for luma), so a block
  at the plane's very end, and any block that reaches past the picture's edge, is filtered
  from a copied window as before, and written straight all the same. `Window` gains `part`,
  which reads some of a row.
- **A quarter sample averaged where it lies.** A quarter sample is the mean of two of the
  filters' samples (table 8-12). The second was filtered into a second prediction, zeroed
  first, and the two averaged in a third pass. Now the first is written to the picture and
  the second filter averages its rows with what is there.
- **The second of two predictions averaged where the first lies** (8-273 with the default
  weights): copied and averaged at a whole-sample vector (`simd::copy_mean`), filtered and
  averaged at a half sample, and at a quarter sample, which is itself a mean, made in a
  prediction as before and averaged over the picture (`simd::blend`).
- **A block's set-up.** A slice with default weights works out no weights for its blocks;
  nothing more is called for a plane already written; the two lists' pictures are no longer
  moved into the loop over them.

Blocks with weights that change samples, blocks that are not square (the decoder makes none)
and references read line by line through a woven pair of fields keep the predictions.

## Method

As `2026-12-19-h264-cpu-deblock-bytes.md`: the same five streams, commands and machines, the
x86-64 binaries linked against glibc. "Before" is `main` with
`2026-12-19-h264-cpu-prediction-blocks.md`'s and `2026-12-19-h264-cpu-codes-and-neighbours.md`'s
changes. Instructions and cycles are one run each on one thread on the 4-core machine, which
counts them; wall times there are means over three fresh copies of each binary, and on the
16-thread machine medians of five rounds. Copies of one binary differ by more than the changes
measured here (`2026-12-19-h264-cpu-prediction-blocks.md`), so cycles of one file say little.

## The change

One thread on the 4-core machine:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| instructions before | 12.52 G | 42.35 G | 15.86 G | 44.75 G | 26.88 G |
| instructions after | 12.06 G | 41.18 G | 15.76 G | 44.11 G | 26.12 G |
| | -3.7 % | -2.8 % | -0.6 % | -1.4 % | -2.8 % |
| cycles before | 6.36 G | 24.05 G | 8.19 G | 23.68 G | 13.05 G |
| cycles after | 6.39 G | 22.46 G | 8.10 G | 22.88 G | 13.03 G |

The steps as they were built on one another, from static builds, as a share of `main`'s
count: the filters to the picture, with quarter samples and second predictions averaged
there, take 2.5 %, 2.1 %, 1.0 % and 2.3 % off the 720p, 1080p, MBAFF and field streams and add
1.6 % to the clean one, whose blocks are mostly whole-sample copies of two pictures; averaging
such a copy straight from the reference takes a further 0.5 %, 0.2 %, 0.9 %, 0.1 % and 0.2 %
off the five; and the set-up 0.7 %, 0.5 %, 1.3 %, 0.3 % and 0.4 %.

Wall time, with processor time in brackets and peak memory, before and after, beside ffmpeg:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,245 ms (2,225), 19.9 MiB | 8,010 ms (7,957), 37.3 MiB | 2,815 ms (2,787), 35.9 MiB | 8,121 ms (8,075), 37.8 MiB | 4,539 ms (4,503), 32.7 MiB |
| after, 1 thread | 2,230 ms (2,207), 20.1 MiB | 7,933 ms (7,885), 36.9 MiB | 2,844 ms (2,820), 36.2 MiB | 8,164 ms (8,115), 38.0 MiB | 4,496 ms (4,458), 33.5 MiB |
| ffmpeg, `-threads 1` | 1,288 ms (1,515), 76.0 MiB | 4,866 ms (5,255), 95.7 MiB | 1,680 ms (2,210), 89.6 MiB | 5,201 ms (5,470), 96.3 MiB | 2,694 ms (2,925), 96.1 MiB |
| before, default | 701 ms (2,708), 33.9 MiB | 2,387 ms (9,278), 67.1 MiB | 975 ms (3,763), 67.6 MiB | 2,309 ms (8,967), 75.0 MiB | 1,338 ms (5,212), 56.0 MiB |
| after, default | 699 ms (2,692), 33.8 MiB | 2,371 ms (9,207), 66.7 MiB | 983 ms (3,780), 68.4 MiB | 2,312 ms (8,968), 75.4 MiB | 1,328 ms (5,180), 57.0 MiB |
| ffmpeg, default | 537 ms (1,745), 100.6 MiB | 1,649 ms (5,795), 156.3 MiB | 767 ms (2,590), 155.3 MiB | 1,706 ms (5,760), 149.0 MiB | 951 ms (3,225), 129.6 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 653 ms (650), 19.3 MiB | 2,664 ms (2,650), 36.3 MiB | 816 ms (810), 35.1 MiB | 2,914 ms (2,900), 36.8 MiB | 1,442 ms (1,430), 32.4 MiB |
| after, 1 thread | 650 ms (640), 19.5 MiB | 2,636 ms (2,620), 36.2 MiB | 818 ms (800), 35.0 MiB | 2,907 ms (2,900), 37.0 MiB | 1,455 ms (1,440), 32.3 MiB |
| ffmpeg, `-threads 1` | 386 ms (420), 53.9 MiB | 2,072 ms (2,160), 97.4 MiB | 580 ms (660), 91.1 MiB | 2,461 ms (2,530), 100.7 MiB | 917 ms (980), 98.3 MiB |
| before, default | 100 ms (1,130), 67.2 MiB | 354 ms (4,120), 138.4 MiB | 176 ms (1,510), 135.2 MiB | 474 ms (3,710), 159.3 MiB | 189 ms (2,490), 116.5 MiB |
| after, default | 100 ms (1,140), 67.8 MiB | 351 ms (4,070), 141.2 MiB | 175 ms (1,510), 132.2 MiB | 470 ms (3,720), 160.9 MiB | 190 ms (2,490), 108.6 MiB |
| ffmpeg, default | 82 ms (790), 159.9 MiB | 291 ms (3,180), 282.9 MiB | 147 ms (1,290), 251.5 MiB | 361 ms (3,120), 231.1 MiB | 147 ms (1,600), 237.7 MiB |

Eight fresh copies of each binary on the 4-core machine, one thread, wall ms:

| | before | after |
|---|---|---|
| 720p Main CAVLC | 2,215 to 2,257, mean 2,235 | 2,199 to 2,239, mean 2,216 |
| clean 1080p | 2,795 to 2,844, mean 2,818 | 2,820 to 2,867, mean 2,846 |
| 1080i fields | 4,460 to 4,621, mean 4,512 | 4,455 to 4,559, mean 4,497 |

The clean stream's 1.0 % is outside what its copies give (a standard deviation of 16 ms). A
time profile puts it nowhere in particular: inter prediction's own functions take 3 % fewer
samples there than before, and the rest of the decoder a little more, spread thin. A build
that keeps blocks predicted from two pictures on the old path is as slow (static builds:
2,920 ms before, 2,964 after, 2,958 with that), so the averaging in place is not the cause.
It is not explained.

At default threads Pieria takes 1.19 to 1.30 times ffmpeg's wall time on the 16-thread machine
and 1.28 to 1.44 times on the 4-core one. Peak memory stays below ffmpeg's.

## What is left

- The clean stream's unexplained 1 % on the 4-core machine.
- The filters themselves: SSE2 widens every sample to 16 bits before the 6-tap sums;
  multiply-and-add on bytes (SSSE3, checked for at run time) is not tried.
- A block's set-up, spread thin: explicit weights are worked out for each plane of each
  block.
