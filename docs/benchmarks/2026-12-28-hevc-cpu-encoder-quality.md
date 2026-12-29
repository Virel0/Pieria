# H.265 encoding on the processor: a constant quality, 2026-12-28

`pieria-hevcenc` at `Rate::Quality` against ffmpeg's libx265 at `-preset medium -crf`, the job
that shrinks files. SSIM is of all planes, by ffmpeg's filter, and decides at the bits spent.

At the SSIM of CRF 20 Pieria takes 11.2 % fewer bits on the mean of 19 excerpts, and fewer on each
of them. It needs less than a third of the memory. On a low-power x86-64 machine it takes 0.57 to
0.76 times libx265's wall time on three jobs of four, and 1.11 times on the fourth, an excerpt of
fast motion and much detail: the speed rule isn't met there.

## Where the encoder stood

At a constant quantiser, before this mode, it took 23.6 % more bits than `medium` at the SSIM of CRF
20 on the same excerpts, from 0.2 to 48 % more. Against `veryfast` it had been level or ahead.

## Bits at the same SSIM

Excerpts of an open film (F, by the second they start at, 72 to 144 pictures at 1280x544, F 700 at
1920x816) and an open animation (A, 120 or 240 pictures at 640x360), at 24 pictures a second. aarch64
builds. Bits against libx265's, from curves over qualities and CRFs 16 to 26, at the SSIM that CRF
20 has; and the mean over the range (BD-rate, Bjøntegaard 2001). The last columns are the two at
the same number, 20:

| Excerpt | At CRF 20's SSIM | BD-rate | libx265 `-crf 20` | Quality 20 |
|---|---:|---:|---|---|
| F 60 | -10.6 % | -11.8 % | 1486 kbit/s, 0.99156 | 1028 kbit/s, 0.99016 |
| F 60, 10 bits | -10.2 % | -11.4 % | 1348, 0.99353 | 957, 0.99235 |
| F 150, a fade | -2.9 % | -5.9 % | 1158, 0.99135 | 975, 0.99054 |
| F 170, 10 bits | -7.0 % | -6.6 % | 1254, 0.99201 | 1266, 0.99251 |
| F 250 | -9.7 % | -9.8 % | 2987, 0.98785 | 2117, 0.98534 |
| F 280 | -13.0 % | -12.7 % | 1408, 0.99168 | 1388, 0.99235 |
| F 390 | -10.2 % | -10.8 % | 2704, 0.98679 | 1731, 0.98307 |
| F 420 | -24.6 % | -23.6 % | 444, 0.99612 | 395, 0.99635 |
| F 480, 10 bits | -5.6 % | -6.8 % | 1369, 0.99100 | 1129, 0.99015 |
| F 500 | -16.6 % | -17.0 % | 1476, 0.99156 | 1231, 0.99156 |
| F 520 | -15.1 % | -15.7 % | 1344, 0.99087 | 1103, 0.99067 |
| F 610 | -14.6 % | -13.3 % | 1662, 0.99257 | 1344, 0.99226 |
| F 700 | -3.5 % | -3.5 % | 2823, 0.99088 | 3158, 0.99165 |
| F 730 | -6.8 % | -6.8 % | 1328, 0.99279 | 1483, 0.99424 |
| A 60 | -8.0 % | -7.7 % | 474, 0.99229 | 525, 0.99335 |
| A 150 | -13.2 % | -13.2 % | 491, 0.99186 | 534, 0.99389 |
| A 150, half as long | -15.8 % | -14.7 % | 654, 0.99062 | 707, 0.99291 |
| A 330 | -14.1 % | -14.1 % | 487, 0.99088 | 503, 0.99225 |
| A 420 | -11.3 % | -11.1 % | 1896, 0.98553 | 1703, 0.98572 |
| mean | -11.2 % | -11.4 % | | |

The settings were chosen on F 150, 420 and 610 and A 60 and 330. F 170, 280, 390, 500 and 730 and A
420 were coded only once all but the last savings of time were in: 10.8 % fewer bits on their
mean.

libx265 spends bits on what SSIM doesn't see, its psychovisual options, which are on by
default. With `psy-rd=0:psy-rdoq=0` it does better by SSIM, and Pieria takes 8.1 % fewer bits
than that on the mean, BD-rate, and 1.4 % fewer at the least. How the two look side by side
hasn't been judged by eye.

The quality's number is set so that SSIM comes out as with the same CRF: over the 19 excerpts the
mean difference is 0.19, 0.08, 0.10, 0.09 and -0.05 dB at 16, 18, 20, 23 and 26. One excerpt is
up to 1.7 dB off, as the two share a film's bits out differently.

## Time and memory

x86-64, 4 cores, SSE4.2 and no AVX, glibc build, the machine reserved, a load average of 0.72
before the runs, 4 threads. Each figure is of the slower of two runs in turn, which were within
0.07 s of each other. Pieria is at the whole quality nearest to CRF 20's SSIM:

| Excerpt | Pieria | libx265 `medium` | Wall |
|---|---|---|---:|
| F 420, 96 pictures, 21: 0.99695 | 2.41 s, 8.9 s, 66 MiB, 134 kB | 4.24 s, 14.9 s, 264 MiB, 183 kB, 0.99699 | 0.57 x |
| F 610, 96 pictures, 19: 0.99278 | 3.43 s, 12.7 s, 63 MiB, 887 kB | 4.49 s, 15.0 s, 271 MiB, 980 kB, 0.99252 | 0.76 x |
| F 610 at 1920x816, 48 pictures, 20: 0.99277 | 3.03 s, 11.1 s, 121 MiB, 791 kB | 4.29 s, 16.1 s, 448 MiB, 994 kB, 0.99309 | 0.71 x |
| F 390, 96 pictures, 17: 0.98789 | 10.72 s, 41.8 s, 64 MiB, 1371 kB | 8.98 s, 33.1 s, 271 MiB, 1350 kB, 0.98678 | 1.19 x |
| F 390, 18: 0.98609 | 9.55 s, 37.2 s, 64 MiB, 1133 kB | the same | 1.06 x |

Between 17 and 18 F 390 has CRF 20's SSIM, at about 1.11 times the time and a tenth fewer bits.

aarch64, 16 cores, default threads, the machine shared at a load average of 10 to 13, so
provisional, the fastest of four runs in turn at 20 and CRF 20: 0.76 s against 0.93 on F 420, 0.97
against 1.16 on F 610, 1.19 against 1.35 on F 390, 0.63 against 0.89 on F 480 at 10 bits, and 1.32
against 1.22 on F 700 at 1920x816. F 390 has less SSIM there than libx265 and F 700 more, so at the
same SSIM the first would take longer than that and the second less.

Memory on aarch64 at 1280x544 came to 73 to 98 MiB at 8 bits against libx265's 402 to 433. A
stream of 720 pictures took 106 MiB, and one of 2160 took 108 and 114.

## With a cap

Quality 20 with a cap, against `-crf 20 -maxrate -bufsize`, with a buffer of two seconds of the
cap. The buffer's least is by the model of `2026-12-28-hevc-cpu-encoder-rate.md`:

| Excerpt and cap | Pieria: rate, SSIM, buffer's least | libx265 |
|---|---|---|
| F 610, 1200 kbit/s | 1268, 0.9918, 36 % | 1240, 0.9908, 53 % |
| F 610, 2000 kbit/s | 1344, 0.9923, 71 % | 1675, 0.9926, 67 % |
| F 520, 1500 kbit/s | 1102, 0.9907, 76 % | 1342, 0.9908, 75 % |
| F 150, 1000 kbit/s | 951, 0.9904, 42 % | 1071, 0.9909, 40 % |
| A 60, 400 kbit/s | 448, 0.9920, 13 % | 416, 0.9915, 21 % |
| F 700, 2000 kbit/s | 2470, 0.9905, 31 % | 2226, 0.9894, 58 % |

Six seconds spend what the buffer held at their start, so a rate may be over its cap. Where a cap
of 1.5 to 4 Mbit/s left room, three streams of four were the same bytes as without it, and the
fourth 0.1 % larger.

## What each part gave

BD-rate at the time each was added, on the five excerpts the settings were chosen on unless said:

| Part | Bits |
|---|---:|
| Fades predicted by weights, on F 150 | -6 % |
| Half samples in the look ahead, on F 150 | -5 % |
| Pictures and blocks up to 10 and 8 steps apart, 16 pictures looked ahead at | several % |
| Levels chosen by their cost | -2 to -3 % |
| Quarters tried where a settled block isn't smooth all over | -1.7 % |
| Vectors searched for each unit of 8 | -1.2 % |
| Two intra modes in full everywhere | -0.9 to -1.2 % |
| Quantisers by blocks of 16 for blocks of 64 | -0.5 % |
| Five merge candidates for three | -0.4 % |
| Searches started from the look ahead's vectors, on F 480 | -18 % |
| the same on seven other excerpts | -1.0 % |

F 480, a fast pan, took 15 % more bits than libx265 before the last of these: P pictures are up to
four pictures from what they are predicted from, and its vectors were out of the search's reach.
libx265 takes 38 % more bits there with its own search cut to 16 samples.

What saved time, on eight excerpts, instructions on aarch64 and bits: full trials left out where
Hadamard sums say they can't win, 12.2 % and 0.1 % more bits; units of 64 left out where every
neighbour is of 16 or less, 2.7 % and 0.1 % fewer; and merge candidates given up once luma alone
costs more than the best way, 1.5 to 4 % for the same bytes, in every mode.

Tried and left out: a look ahead of 24 or 32 pictures (nothing), four intra modes in key
pictures (nothing), searching where a merged block needs no levels (-1.0 % for 15 % more
instructions), a longer reach for the look ahead (nothing), units of 8 searched only where the
block of 16 is no noise (+1.5 % for 5 % fewer instructions), giving intra modes up after four
(+0.1 % for 1.2 % fewer) and taking the search's own measure of a vector (+0.2 % for 1.8 % fewer).

## Checks

- At a constant quantiser and at bit rates six streams at 8 and 10 bits are the same bytes as
  before, for 0.5 to 1.7 % fewer instructions.
- Seven streams of this mode, at 8 and 10 bits, qualities 16 to 26, with and without a cap, decode
  in ffmpeg to the encoder's reconstruction, and are the same bytes on 1, 2 and 7 threads.
- `hevc_encode`, which now reaches this mode and its cap, ran 17 231 inputs in three minutes, and
  `hevcenc_simd` 1 727 970 in two, with nothing found.
