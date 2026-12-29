# H.265 encoding on the processor: detail in motion, and whole films, 2026-12-28

`pieria-hevcenc` before and after work on its time where there is much detail in fast motion, on
how a constant quality spends bits over a film, and on two of that mode's tools at a bit rate.
Before is the encoder of `2026-12-28-hevc-cpu-encoder-quality.md`. libx265 is ffmpeg's, at
`-preset medium -crf 20` for the constant quality and `-preset veryfast` for bit rates. SSIM is of
all planes, by ffmpeg's filter, and decides at the bits spent.

- On the dense excerpt that broke the speed rule Pieria now takes 0.94 times libx265 `medium`'s wall
  time at its SSIM on a low-power x86-64 machine, where it took 1.14, for 10.7 % fewer bits.
- 30 seconds of 10-bit HDR10 animation took 6.5 % more bits than libx265 at that SSIM and now take
  0.7 % fewer, in 0.61 times its time.
- To a bit rate twelve excerpts take 4 % fewer bits than before.
- One excerpt of 19, a fade, now takes 2.6 % more bits than libx265, where it took 2.9 % fewer.

## Time and memory at a constant quality

x86-64, 4 cores, SSE4.2 and no AVX, glibc builds, the machine reserved, a load average under 1
before each group, 4 threads, one run each. Excerpts are named as in the page before. Where no
whole quality has CRF 20's SSIM, the time is straight between the two beside it:

| Excerpt | Before | Now | libx265 `medium` | Now against libx265 |
|---|---|---|---|---|
| F 390, 96 pictures | 10.20 s, 65 MiB, -10.1 % bits | 8.41 s, 64 MiB | 8.98 s, 269 MiB | 0.94 x, -10.7 % bits |
| F 610, 96 pictures | 3.40 s, 64 MiB, -13.3 % | 3.01 s, 66 MiB | 4.43 s, 273 MiB | 0.68 x, -15.2 % |
| F 420, 96 pictures | | 2.38 s, 66 MiB | 4.20 s, 262 MiB | 0.57 x, -22.3 % |
| F 610 at 1920x816, 48 pictures | | 2.98 s, 125 MiB | 4.42 s, 444 MiB | 0.67 x, -15.4 % |
| HDR10, 1920x818, 720 pictures | | 40.95 s, 225 MiB | 67.10 s, 718 MiB | 0.61 x, -0.7 % |

The HDR10 time is at quality 19, which has a little more SSIM than CRF 20.

aarch64, 16 cores, default threads, the machine shared at a load average of 4 to 12, so
provisional, the fastest of five runs in turn (of two for HDR10), at a whole quality near that
SSIM:

| Excerpt | Before | Now | libx265 `medium` |
|---|---|---|---|
| F 390 | 1.44 s at 17, 89 MiB | 1.13 s at 18, 84 MiB | 1.33 s, 408 MiB |
| F 420 | 0.73 s at 21, 88 MiB | 0.69 s at 20, 93 MiB | 0.92 s, 403 MiB |
| F 610 | 0.97 s at 20, 90 MiB | 0.86 s at 19, 91 MiB | 1.15 s, 432 MiB |
| F 610 at 1920x816 | 0.54 s at 19, 150 MiB | 0.49 s at 19, 168 MiB | 0.65 s, 614 MiB |
| HDR10 | 6.16 s at 20, 283 MiB | 5.77 s at 19, 281 MiB | 7.13 s, 1001 MiB |

What saved it, in instructions on aarch64 for F 390 at quality 18:

| Part | Instructions |
|---|---:|
| Only the block rounded, not all of its scratch, and the search's predictions kept | -9.8 % |
| Levels chosen without visiting zeros or copying state, for the same bytes | -5.0 % |
| NEON for the forward transforms, for the same bytes | -3.6 % |

A profile had put the choice of levels at an eighth of the time. The largest saving was elsewhere:
each prediction the search tried was rounded over 4,096 samples or more, though it may have 64.

The forward transforms on aarch64, nanoseconds a block, the twin and then NEON:

| Block | Transform | With its levels |
|---|---|---|
| 8x8 | 85, 17 | 128, 38 |
| 16x16 | 167, 86 | 306, 198 |
| 32x32 | 1527, 973 | 1664, 1078 |

## Bits over a film

The HDR10 clip, 720 pictures of several scenes, and the same 30 seconds in 8 bits, against
libx265 at CRF 20's SSIM, and BD-rate over CRFs 18 to 26:

| Clip | Before | Now |
|---|---|---|
| HDR10, 10 bits | +6.5 %, BD-rate +1.9 % | -0.7 %, BD-rate -5.3 % |
| 8 bits | -0.7 %, BD-rate -0.2 % | -7.1 %, BD-rate -7.1 % |

It wasn't the bit depth: the same change gains as much at 8 bits. By stretches of 48 pictures,
Pieria spent 20 to 50 % more than libx265 on still scenes and 20 to 55 % less on moving ones, though
a kilobyte more gained the moving ones 1.2 to 5 times the SSIM it gained the still ones. P pictures
were three steps finer for each doubling of what later pictures take from them. At two steps:

| Steps for P, for key pictures | HDR10 | 8 bits | 18 excerpts |
|---|---:|---:|---:|
| 3, 3, as before | 0 | 0 | 0 |
| 2, 2 | -6.6 % | -6.2 % | +0.7 % |
| 2, 3, taken | -6.8 % | -6.6 % | +0.1 % |
| 1.5, 3 | -7.7 % | -7.5 % | +1.1 % |

BD-rate against before, with nothing else changed. Each excerpt is mostly one
scene, which is why they hadn't shown it. The scale of qualities was fitted again: over the
excerpts SSIM is within 0.1 dB of the same CRF's at 16, 18, 20, 23 and 26.

Against libx265 at CRF 20's SSIM:

| Excerpt | Before | Now | libx265 `-crf 20` | Quality 20 now |
|---|---:|---:|---|---|
| F 60 | -10.6 % | -11.3 % | 1486 kbit/s, 0.99155 | 1124 kbit/s, 0.99073 |
| F 60, 10 bits | -10.2 % | -10.7 % | 1348, 0.99353 | 1033, 0.99279 |
| F 150, a fade | -2.9 % | +2.6 % | 1158, 0.99135 | 868, 0.98937 |
| F 170, 10 bits | -7.0 % | -9.0 % | 1254, 0.99201 | 1146, 0.99203 |
| F 250 | -9.7 % | -9.7 % | 2987, 0.98785 | 2390, 0.98667 |
| F 280 | -13.0 % | -9.6 % | 1408, 0.99168 | 1295, 0.99178 |
| F 390 | -10.2 % | -10.7 % | 2704, 0.98679 | 1948, 0.98457 |
| F 420 | -24.6 % | -22.2 % | 444, 0.99611 | 373, 0.99623 |
| F 480, 10 bits | -5.6 % | -9.1 % | 1369, 0.99100 | 1092, 0.99013 |
| F 500 | -16.6 % | -14.4 % | 1476, 0.99156 | 1205, 0.99129 |
| F 520 | -15.1 % | -14.2 % | 1344, 0.99086 | 1091, 0.99055 |
| F 610 | -14.6 % | -16.3 % | 1662, 0.99257 | 1286, 0.99214 |
| F 700 | -3.5 % | -9.6 % | 2823, 0.99088 | 2721, 0.99122 |
| F 730 | -6.8 % | -6.7 % | 1328, 0.99279 | 1328, 0.99333 |
| A 60 | -8.0 % | -10.5 % | 474, 0.99229 | 482, 0.99303 |
| A 150 | -13.2 % | -16.8 % | 491, 0.99186 | 485, 0.99331 |
| A 150, half as long | -15.8 % | -19.2 % | 654, 0.99062 | 651, 0.99252 |
| A 330 | -14.1 % | -12.5 % | 487, 0.99087 | 465, 0.99157 |
| A 420 | -11.3 % | -11.3 % | 1896, 0.98553 | 1805, 0.98661 |
| mean | -11.2 % | -11.6 % | | |

At that SSIM the excerpts take 13.5 % fewer instructions together than before.

Tried and left out: chroma's quantiser a step finer or coarser than luma's (within 0.4 %,
though chroma has more SSIM than libx265's and luma less), the bits of whole scenes levelled with
B pictures included (HDR10 -4.3 %, excerpts +0.6 %), a limit of six steps to a picture (-4.8 % and
+0.5 %), and an intra cost counted higher in the look ahead (HDR10 +2 %).

## To a bit rate

Twelve excerpts, HDR10 among them, at 0.5, 1, 2 and 4 Mbit/s, each the most a decoder takes in too,
with a buffer of two seconds. BD-rate against before:

| Part | Bits | Instructions |
|---|---:|---:|
| The search as above | -0.3 % | -10.5 % |
| and started from the look ahead's vectors | -1.3 % | -10.7 % |
| and quantisers by blocks of 16 | -2.8 % | -8.2 % |
| and three steps, not two, for each doubling of a picture's worth, up to six | -4.0 % | -9.0 % |

Four steps gave -4.6 %, but less on HDR10 and on two film excerpts, and weren't taken.

A minute of film at 1280x544, 1440 pictures from 300 seconds in, a key picture every six seconds,
on the x86-64 machine:

| Rate | Encoder | Wall, processor, memory | Rate | Buffer's least | SSIM |
|---|---|---|---:|---:|---|
| 1 Mbit/s | before | 52.5 s, 207 s, 50 MiB | +0.2 % | 35 % | 0.98695, 18.84 dB |
| | now | 49.6 s, 195 s, 50 MiB | +0.2 % | 34 % | 0.98716, 18.91 dB |
| | libx265 `veryfast` | 65.2 s, 245 s, 279 MiB | +0.7 % | 32 % | 0.98542, 18.36 dB |
| 2.5 Mbit/s | before | 83.8 s, 331 s, 49 MiB | -0.2 % | 39 % | 0.99252, 21.26 dB |
| | now | 77.2 s, 305 s, 50 MiB | -0.2 % | 39 % | 0.99264, 21.33 dB |
| | libx265 `veryfast` | 82.6 s, 308 s, 277 MiB | +0.1 % | 44 % | 0.99214, 21.04 dB |

So the speed rule holds there at 0.76 and 0.94 times libx265's time. Fifteen excerpts at 0.3, 0.8
and 2 Mbit/s with buffers of one and two seconds never ran the modelled buffer empty: its least was
3 % of its size, where it was 2 % before.

## At a constant quantiser

The search changed last there, as the recorded streams of the tests (`tests/files/decoded.txt`) held
bytes that depended on it: at two of the eight quarter samples around a whole one it read what an
earlier block had left in the scratch. They were recorded again. On nine excerpts of 48 to 144
pictures, one of them of 10 bits, at quantisers 22, 26 and 30 on aarch64, it takes 1.6 to 6.1 % fewer
instructions, 4.2 % on the mean, and at the same SSIM 0.7 % fewer to 0.1 % more bits, 0.3 % fewer on
the mean.

## Still open

F 150 is the one excerpt on which libx265 now does better. P pictures at three steps suit it.

## Checks

- At a constant quantiser streams were the same bytes as before up to the last change, for 5.5 and
  6.9 % fewer instructions on two excerpts. After it ffmpeg decodes the 25 recorded streams without
  a warning, to the encoder's reconstruction.
- Ten streams of every mode, at 8 and 10 bits, with and without a cap, decode in ffmpeg to the
  encoder's reconstruction, and are the same bytes on 1, 2 and 7 threads.
- An excerpt at two qualities and the minute at 1 Mbit/s are the same bytes from the aarch64 and the
  x86-64 build.
- Capped at 0.4 to 3 Mbit/s, seven streams of quality 20 leave the buffer 18 % full at the least.
- `hevcenc_simd` ran 1 955 503 inputs in two minutes, and `hevc_encode` 18 617, with nothing found.
