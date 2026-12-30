# MPEG-4 Part 2 against ffmpeg on the small x86-64 machine, 2026-12-29

On the small x86-64 machine the decode of an HD film went from 1.07 times ffmpeg's wall time to 0.87
on four threads, and from 1.22 to 0.99 on one. An HD `transcode` through VA-API went from 1.04 to 0.97.
Only quarter samples on one thread still take longer than ffmpeg's, 1.05 times. Decoding takes the
memory it did, about half of ffmpeg's in HD; `transcode` takes 4 MB more.

## Method

The machine, ffmpeg 9.1 and the clips are those of `2026-12-28-mpeg4-part2.md`: four cores, SSE4.2 and no
AVX, and 960 frames of Sintel encoded by ffmpeg's `mpeg4`. The machine was idle when a set began; the
builds before and after and ffmpeg (`-threads N -f m4v -i FILE -f null -`) took turns, seven runs each.
Pieria's hands every frame on and writes none. glibc builds.

The least wall time and the median, then the largest peak memory.

## One thread

| | Before | After | ffmpeg | Ratio before | Ratio after |
|---|---|---|---|---:|---:|
| 1920x816 | 3.47, 3.49 s, 32 MB | 2.82, 2.83 s, 32 MB | 2.85, 2.86 s, 67 MB | 1.22 | 0.99 |
| 720x304 | 0.54, 0.55 s, 9 MB | 0.46, 0.47 s, 9 MB | 0.47, 0.47 s, 58 MB | 1.17 | 1.00 |
| 720x304, quarter samples | 0.72, 0.72 s, 9 MB | 0.62, 0.63 s, 9 MB | 0.59, 0.60 s, 58 MB | 1.20 | 1.05 |

## Four threads, the default there

| | Before | After | ffmpeg | Ratio before | Ratio after |
|---|---|---|---|---:|---:|
| 1920x816 | 1.13, 1.14 s, 43 MB | 0.93, 0.93 s, 43 MB | 1.06, 1.07 s, 83 MB | 1.07 | 0.87 |
| 720x304 | 0.19, 0.20 s, 11 MB | 0.18, 0.18 s, 11 MB | 0.26, 0.26 s, 61 MB | 0.77 | 0.69 |
| 720x304, quarter samples | 0.23, 0.24 s, 11 MB | 0.21, 0.22 s, 11 MB | 0.27, 0.28 s, 61 MB | 0.86 | 0.79 |

## `transcode` to H.264 through VA-API

The same film in AVI, at the default threads, against ffmpeg's `h264_vaapi` at the same bitrate from frames
decoded on the processor; seven runs in HD, five at 720x304. The files written are the same before and
after, byte for byte.

| | Before | After | ffmpeg | Ratio before | Ratio after |
|---|---|---|---|---:|---:|
| 1920x816 | 3.89, 3.89 s, 87 MB | 3.64, 3.64 s, 91 MB | 3.72, 3.75 s, 112 MB | 1.04 | 0.97 |
| 720x304 | 0.85, 0.86 s, 44 MB | 0.82, 0.83 s, 48 MB | 0.89, 0.90 s, 78 MB | 0.96 | 0.92 |

## Each step

What each took off the wall time of the build before it, on one thread and on four.

| Step | 1920x816 | 720x304 | 720x304, quarter samples |
|---|---|---|---|
| A macroblock predicted in one call | 16 %, 11 % | 15 %, 9 % | 4 %, 3 % |
| Large frames written past the caches | 4 %, 8 % | level | level |
| Each line interleaved once for quarter samples | level | 1 % | 5 %, 4 % |
| Both chroma blocks at once without luma | level | level | 4 % |

- **One call:** each block was predicted, averaged and added to in calls of their own, with the checks of
  its place made again in each, and the samples stored and loaded between them. A macroblock whose
  vectors stay inside the picture is now predicted with its residual added in one function compiled
  for SSE4.1.
- **Past the caches:** in frames of 2^20 luma samples or more, eight macroblocks are made in a buffer and
  their whole cache lines go straight to memory, as `docs/decisions/simd.md` allows. The lines the next
  eight are predicted from are asked for ahead of time. Smaller frames fit the caches and are written as before.
- **Quarter samples:** the filter across paired up the samples of a line again for each pair of taps.
- **In `transcode`:** each frame was laid out as NV12 and then copied whole for the encoder's thread. The
  buffer itself is handed over now: 3.80 to 3.66 s in HD, the medians of five.

## Tried and left out

- Asking for the lines each vector points at, macroblock by macroblock: 7 million more mispredicted
  branches, and no gain.
- Asking for lines 16 rows further down, or only as far as the second cache: no better.
- A shorter inverse transform for blocks with one coefficient besides the first: 0.1 to 0.5 %.
- Making a quarter-sample prediction only as large as its next step needs: nothing.

## What is left

Quarter samples on one thread, at 1.05 times ffmpeg's time. aarch64 wasn't timed; it has none of the steps
in x86-64's instructions. MPEG-2's frames are still copied once more on their way to the encoder.
