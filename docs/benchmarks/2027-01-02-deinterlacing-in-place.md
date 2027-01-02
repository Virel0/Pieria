# Making pictures whole where the decoder has them, 2027-01-02

What lies between the H.264 decoder and encoder in a conversion of interlaced video, before and after
four changes. On a low-power x86-64 machine with four cores, 24 s of 1920x1080 interlaced (600 pictures) to 720 rows
take 11.15 s where they took 11.98, in a little less memory. Every job puts out the same bytes as before.
Beside ffmpeg, with the H.264 decoder's latest change in the build too, that job is at 1.04 of its time.

## Jobs

Both builds in turns, three runs each, on the quiet machine; medians. `transcode --encoder cpu --rate-control cbr`
in segments of 6 s, and cycles of all threads together:

| Job | Time before | After | Cycles before | After | Peak memory before | After |
|---|---|---|---|---|---|---|
| 1080i to 720 rows | 11.98 s | 11.15 s | 126.2 G | 119.7 G | 162 MiB | 153 MiB |
| 1080i | 16.75 s | 16.01 s | 181.8 G | 174.1 G | 227 MiB | 224 MiB |
| 1080i to 720 rows, left woven | 10.46 s | 10.15 s | 113.2 G | 110.6 G | 147 MiB | 143 MiB |
| 1080p to 720 rows | 8.66 s | 8.39 s | 93.7 G | 91.0 G | 146 MiB | 140 MiB |
| 576i MPEG-2, 48 s | 6.89 s | 6.82 s | 74.8 G | 74.1 G | 55 MiB | 54 MiB |
| 576i MPEG-2, left woven | 6.24 s | 6.18 s | 67.6 G | 67.4 G | 52 MiB | 51 MiB |

The jobs left woven and the progressive one don't make pictures whole. What they gain is the scaler's, and how
the code happens to lie.

Where code lies moves a build of this size by 1 to 3 %, so both were also built with every
function on a boundary of 32 bytes, and of 64. Cycles of the same jobs, medians of two runs. At 32 the later build lacks the last change
below, which none of these jobs reaches:

| Job | 32, before | After | 64, before | After |
|---|---|---|---|---|
| 1080i to 720 rows | 126.6 G | 121.1 G | 127.7 G | 121.5 G |
| 1080i | 183.4 G | 175.4 G | 185.9 G | 177.5 G |
| 1080i to 720 rows, left woven | 114.4 G | 110.9 G | 114.9 G | 112.7 G |
| 1080p to 720 rows | 94.7 G | 91.8 G | 97.1 G | 91.6 G |
| 576i MPEG-2, 48 s | 78.1 G | 75.6 G | 80.2 G | 75.2 G |
| 576i MPEG-2, left woven | 69.5 G | 68.1 G | 72.2 G | 68.5 G |

## Beside ffmpeg

The same machine, medians of five runs in turns with ffmpeg's, as `2027-01-01-deinterlacing.md` has them. This
build also has the decoder of `2027-01-02-h264-cpu-neighbours.md`, which finds the neighbours of an interlaced
frame's macroblocks once:

| Job | ffmpeg | Pieria | Of ffmpeg's time | Before both |
|---|---|---|---|---|
| 1080i to 720 rows | 9.81 s, 302 MiB | 10.18 s, 158 MiB | 1.04 | 1.14 |
| 1080i | 16.16 s, 451 MiB | 15.06 s, 229 MiB | 0.93 | 0.99 |
| 1080i to 720 rows, left woven | 8.87 s, 297 MiB | 9.27 s, 146 MiB | 1.05 | 1.10 |
| 1080p to 720 rows | 8.56 s, 298 MiB | 8.40 s, 146 MiB | 0.98 | 1.01 |
| 1920x800 film to 720 rows | 11.75 s, 319 MiB | 11.45 s, 135 MiB | 0.97 | |
| 1920x800 film | 14.11 s, 365 MiB | 13.30 s, 152 MiB | 0.94 | |

The film is Tears of Steel (Blender Foundation, CC BY 3.0). All but the last job were
compared with the build before both changes and put out the same bytes.

## Each change

- **Lines made as the scaler asks for them, from the decoder's memory.** The decoder's pictures were copied,
  made whole into another buffer by two threads, and scaled from there by two more. Now one pair of threads does
  all of it, and nothing is copied. Alone it takes 2.4 % off the cycles of the job to 720 rows at either
  boundary, but added 1.5 % without one. Reads that miss the last cache fall by a fifth.
- **Movement and logos measured in one pass over a line each.** Five lines' differences became movement in two
  passes with rows written between them, and the logos' test was spread to the sides in another. Both keep the
  blocks on either side in registers now. The weights of two lines that count the same are looked up once,
  and no loop widens samples it needn't. Making a picture of 1920x1080 whole takes 12.2 million cycles on
  one thread there and not 16.5, and on an arm64 desktop 1.24 ms and not 1.60.
- **One set of weights for a row across** at ratios where every four samples are the four before them some
  samples on. x86-64 alone: NEON's loop wasn't changed.
- **Taps cut to length once** where they lie too far apart to be read four samples at a time.

| One picture of 1920x1080, scaled on one thread | x86-64 before | After | arm64 before | After |
|---|---|---|---|---|
| to 1280x720 | 3.00 ms | 2.54 ms | 1.10 ms | 1.10 ms |
| to 960x540 | 2.49 ms | 2.18 ms | | |
| to 854x480 | 7.95 ms | 5.95 ms | 2.81 ms | 2.18 ms |
| to 640x360 | 5.20 ms | 4.09 ms | 2.01 ms | 1.66 ms |
| to 1690x720 | 3.57 ms | 3.60 ms | 1.24 ms | 1.24 ms |

The `deinterlace` fuzz target found a fault in the first change: where a picture was shared
otherwise than the one before, a share of one line handed on counts it hadn't kept up. A test holds that now.

## Tried and left out

- **Leaving a block early where nothing stands out** in the logos' test: the branches are guessed wrong often
  enough to cost more than the work they save, on both processors.
- **The outer lines' means in a pass of their own**: 1.5 % slower.
- **The encoder's half samples streamed like movement**: 16x16 took 1,077 ns and not 984.
- **The encoder's search making the best block's samples again at the end**, instead of copying each that is
  the best for a while: 3 % more cycles for the job, measured at one boundary.

What is left of copying and clearing memory is spread over some twenty places in the decoder and encoder, none
over 0.3 % of the job.
