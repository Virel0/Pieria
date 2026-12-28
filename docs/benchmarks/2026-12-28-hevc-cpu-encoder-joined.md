# H.265 encoding on the processor: held to a rate with all its tools, 2026-12-28

`pieria-hevcenc` held to a rate, once sample adaptive offset, vectors from other pictures' motion
and interpolation with SSE4.1 (`2026-12-28-hevc-cpu-encoder-tools.md`) had joined quantisers by
block and the hold on a picture's bits (`2026-12-28-hevc-cpu-encoder-hold.md`), and after four
changes for speed that leave every byte as it was. The clip, libx265's command and the buffer
model are those of `2026-12-28-hevc-cpu-encoder-rate.md`.

At the same rate a minute of film gains 0.1 to 0.3 dB of SSIM, which leaves it 0.3 dB behind
libx265 `veryfast` from 2.5 Mbit/s up and 0.8 dB at 1 Mbit/s. At 8 Mbit/s it still takes about twice
libx265's processor time. On a low-power x86-64 machine it needs 1.1 to 1.5 times libx265's wall
time, so the speed rule isn't met there.

## A minute of film

aarch64, 16 cores, Pieria on 12 threads. Before is the encoder of the hold page, run again. Each
run waited for a load average under 12, which other work soon passed, so the times are
provisional; the one marked * ran at 156.

| Size and R | Encoder | Rate | Buffer's least | SSIM all | Wall, processor, memory |
|---|---|---:|---:|---:|---|
| 1280x544, 1 Mbit/s | before | -6.2 % | 26 % | 0.98258 | 10.3 s, 96 s, 87 MiB |
| | now | -7.3 % | 27 % | 0.98301 | 13.3 s, 96 s, 97 MiB |
| | libx265 | +0.5 % | 33 % | 0.98574 | 11.9 s, 62 s, 504 MiB |
| 1280x544, 2.5 Mbit/s | before | -2.3 % | 30 % | 0.99128 | 14.5 s, 148 s, 88 MiB |
| | now | -2.2 % | 30 % | 0.99183 | 13.4 s, 136 s, 89 MiB |
| | libx265 | +0.0 % | 44 % | 0.99234 | 15.2 s, 80 s, 511 MiB |
| 1920x816, 4 Mbit/s | before | -3.4 % | 31 % | 0.99189 | 27.8 s, 312 s, 173 MiB |
| | now | -3.4 % | 29 % | 0.99244 | 30.2 s, 278 s, 181 MiB |
| | libx265 | -0.1 % | 46 % | 0.99289 | 24.6 s, 191 s, 670 MiB |
| 1920x816, 8 Mbit/s | before | -2.6 % | 26 % | 0.99466 | 59.4 s, 494 s, 180 MiB * |
| | now | -2.5 % | 27 % | 0.99498 | 39.9 s, 428 s, 178 MiB |
| | libx265 | -0.2 % | 51 % | 0.99529 | 23.9 s, 214 s, 661 MiB |

Counted by the processor over the whole minute at 1920x816 and 8 Mbit/s, one run each, which
other work disturbs less than times. Cycles depend on which cores a thread is given:

| Encoder | Instructions, thousand millions | Cycles, thousand millions |
|---|---:|---:|
| before | 8 955 | 1 531 |
| joined | 9 122 | 1 561 |
| joined, after the changes for speed | 7 112 | 1 350 |
| libx265 | 3 099 | 753 |

## Clips that strain the buffer

Ten seconds at 640x360 and 600 kbit/s with a buffer of two seconds:

| Clip | Before: rate, buffer's least, SSIM | Now |
|---|---|---|
| a hard cut between two made scenes | +14.0 %, 16 %, 0.97883 | +13.6 %, 18 %, 0.98166 |
| a made scene fading to black | -21.4 %, 43 %, 0.99205 | -21.6 %, 45 %, 0.99342 |
| black | 90 % | 90 % |
| noise | +12.3 %, 21 %, 0.21895 | +15.1 %, 12 %, 0.22719 |

## Low-power x86-64

4 cores, SSE4.2 and no AVX, glibc build, the machine reserved, two seconds of film, the faster of
two runs: wall time, processor time and peak memory. Joined is before the changes for speed. At
8 Mbit/s so short a clip spends the buffer it starts with: Pieria's stream was 2.65 MB and
libx265's 2.28.

| Job | Joined | Now | libx265 | Wall |
|---|---|---|---|---:|
| 330 s, 28 and CRF 26 | | 2.49 s, 9.7 s, 29 MiB | 2.17 s, 7.5 s, 242 MiB | 1.1 x |
| 560 s, 28 and CRF 26 | 4.90 s, 19.3 s, 28 MiB | 4.02 s, 15.8 s, 27 MiB | 3.01 s, 10.9 s, 238 MiB | 1.3 x |
| 560 s, 34 and CRF 32 | | 2.76 s, 10.8 s, 29 MiB | 2.52 s, 8.8 s, 239 MiB | 1.1 x |
| 560 s at 1920x816, 8 Mbit/s | 15.73 s, 62.2 s, 99 MiB | 12.85 s, 50.7 s, 98 MiB | 8.54 s, 32.8 s, 396 MiB | 1.5 x |

## The changes for speed

Instructions on aarch64 for two seconds at 1920x816 and quantiser 22, in thousand millions, each
line with those above it. The streams are the same bytes:

| Step | Instructions |
|---|---:|
| as joined | 267 |
| a hexagon's shared places not tried again, sums of differences that stop early, angular modes a line at a time, half the products down the forward transform's columns | 227 |
| half the products in the inverse transform, bins counted from one table, a sub-block's levels by lines | 223 |
| a reference's lines looked up together for the search | 212 |
| and for interpolation, and the samples at whole places copied | 200 |

With SSE4.1, half the products along the forward transform's lines of 16 and 32 as well. In plain
Rust on aarch64 that took 7 % more instructions, and it was left out there. Not every change was
timed alone on x86-64: the first two lines took the job at 8 Mbit/s from 62.2 to 55.2 s of
processor time, and the rest with the SSE4.1 lines to 50.4.

202 stacks sampled on the low-power machine at 1280x544 and 4 Mbit/s after that have the
forward transform at 23 %, interpolation at 10 %, the inverse transform at 7 %, Hadamard sums at
6 % and the search at whole samples with its sums at 8 %.

## The count a picture is held by

A picture is held by the bits counted as its blocks are chosen, as its rows go through the
arithmetic coder only once their offsets are known. How much more a picture's rows came to than
their count, before with the coder's own bits less the part it still held, and joined with the
offsets in the rows; and the pictures that passed what they may take:

| Clip | Before | Joined | Past what they may take |
|---|---:|---:|---:|
| film, 1280x544, 1 Mbit/s | 0.31 % | 3.75 % | 4, by up to 6 % |
| film, 1280x544, 2.5 Mbit/s | 0.12 % | 1.92 % | 0 |
| film, 1920x816, 4 Mbit/s | 0.11 % | 2.50 % | 1, by 1 % |
| film, 1920x816, 8 Mbit/s | 0.05 % | 1.32 % | 1, by under 1 % |
| the hard cut, 600 kbit/s | 0.29 % | 1.74 % | 0 |
| noise, 600 kbit/s | 0.29 % | 4.30 % | 11, by up to 30 % |

The tenth of its bits that a picture leaves aside covers that on film. In noise at 600 kbit/s
small B pictures pass theirs because the count itself does, by a fifth to a quarter: their first
blocks are coded before anything is known of the picture. The control hears the real size and
the buffer never ran empty.

Keeping 20 to 90 bits a block aside for offsets left the least that noise leaves in the buffer at
9 to 14 % and film as it was, and a higher price for offsets in blocks without levels gained
nothing. Neither was kept.

## Threads

Finishing rows, their offsets and arithmetic coding, one thread at a time for each picture, was
2.1 % of the work on film at 8 Mbit/s. Threads waited for 7 to 10 % of the samples taken, where
they had for 6 to 13 % before, so the pictures follow each other as closely.
