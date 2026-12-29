# H.265 encoding on the processor: the rate on easy pictures, 2026-12-28

`pieria-hevcenc` held to a bit rate, before and after its quantisers go as fine as H.265 has them.
libx265 is ffmpeg's at `-preset veryfast`, with the same rate, cap, buffer and key pictures. SSIM is of
all planes, by ffmpeg's filter.

- 30 seconds of HDR10 at 544 lines spend 90 to 92 % of a rate of 0.5 to 5 Mbit/s, where they spent 29
  to 91 %, and libx265 82 to 92 %.
- At 8 bits what easy scenes left unspent at 2 Mbit/s and more is spent too. On those 30 seconds
  Pieria spends 92 to 93 % and libx265 93 to 97 %. The difference is a fade to black at the end.
- With a buffer of one second nothing changed.

## The cause

The rate control took no quantiser finer than 10 for P pictures, and none under 0, which H.265 has at
10 bits down to -12. Where a scene took fewer bits than the rate at 10, the buffer filled up and the
bits were lost. PQ gives HDR10 pictures less contrast than SDR ones, so they come to that first. The
cap, the buffer's model and the guesses at a picture's bits weren't at fault: up to the
fade that ends each clip below, Pieria now comes within 2 % of the rate.

## Rate and SSIM

Clips of 30 seconds, 720 pictures, 1276x544, 24 pictures a second, a key picture every 6 seconds, the
cap at the rate and the buffer at two seconds of it. Bits against the rate, then SSIM:

| Clip | kbit/s | Before | Now | libx265 |
|---|---:|---:|---:|---:|
| HDR10 | 500 | -8.9 %, 0.99586 | -8.0 %, 0.99586 | -8.5 %, 0.99553 |
| HDR10 | 1,000 | -13.9 %, 0.99770 | -9.6 %, 0.99770 | -10.0 %, 0.99758 |
| HDR10 | 1,500 | -23.0 %, 0.99828 | -9.4 %, 0.99834 | -10.7 %, 0.99834 |
| HDR10 | 2,000 | -32.2 %, 0.99853 | -8.6 %, 0.99872 | -11.2 %, 0.99872 |
| HDR10 | 3,000 | -51.6 %, 0.99862 | -8.0 %, 0.99910 | -13.4 %, 0.99913 |
| HDR10 | 5,000 | -71.0 %, 0.99862 | -9.0 %, 0.99941 | -17.7 %, 0.99943 |
| the same at 8 bits | 500 | -7.1 %, 0.99188 | -7.1 %, 0.99188 | -4.7 %, 0.99146 |
| the same at 8 bits | 1,000 | -7.4 %, 0.99401 | -7.4 %, 0.99401 | -5.8 %, 0.99386 |
| the same at 8 bits | 1,500 | -7.8 %, 0.99493 | -7.4 %, 0.99493 | -5.9 %, 0.99484 |
| the same at 8 bits | 2,000 | -13.5 %, 0.99541 | -8.2 %, 0.99547 | -5.9 %, 0.99541 |
| the same at 8 bits | 3,000 | -31.4 %, 0.99575 | -7.4 %, 0.99618 | -6.5 %, 0.99615 |
| the same at 8 bits | 5,000 | -57.2 %, 0.99582 | -8.0 %, 0.99692 | -7.0 %, 0.99694 |
| another, 8 bits | 500 | -7.8 %, 0.98932 | -7.8 %, 0.98932 | -2.7 %, 0.98867 |
| another, 8 bits | 1,000 | -8.2 %, 0.99262 | -8.2 %, 0.99262 | -4.2 %, 0.99226 |
| another, 8 bits | 1,500 | -8.2 %, 0.99397 | -8.2 %, 0.99397 | -5.0 %, 0.99373 |
| another, 8 bits | 2,000 | -8.1 %, 0.99479 | -8.0 %, 0.99478 | -5.5 %, 0.99463 |
| another, 8 bits | 3,000 | -15.9 %, 0.99563 | -8.2 %, 0.99574 | -6.3 %, 0.99562 |
| another, 8 bits | 5,000 | -43.1 %, 0.99591 | -7.5 %, 0.99679 | -7.1 %, 0.99669 |

All three clips end in three seconds of a fade to black. Without them, over the first 27 seconds, at 1.5
and 3 Mbit/s:

| Clip | Pieria | libx265 |
|---|---:|---:|
| HDR10 | -0.2 %, +1.6 % | -3.6 %, -5.3 % |
| the same at 8 bits | +1.2 %, +1.5 % | 0.0 %, +0.3 % |
| another, 8 bits | +0.8 %, +1.2 % | +0.6 %, +0.4 % |

Black takes next to no bits at any quantiser. libx265 spends 2 to 5 times Pieria's there. Settings
that brought Pieria 1 to 2 % nearer had short clips spend more over their rate, or cost an excerpt 0.1
to 0.3 dB, so none was taken.

Nine excerpts of 96 to 144 pictures, 8 and 10 bits, at 0.5, 1, 2 and 4 Mbit/s, are 5.6 % from the rate
on average, where they were 11.5, and libx265 5.1. Against the same bits before, SSIM is between the
same and 0.09 dB lower, 0.02 on average, and on the HDR10 clip 0.23 lower. That is at the rates where the bits weren't spent before: a
constant quantiser, which is what the old limit came to, shares bits between scenes better than any
rate held to a buffer.

With twice the rate as the cap and four seconds of it as the buffer, as `pieria transcode` has it when
not told `--rate-control cbr`:

| Clip | kbit/s | Before | Now | libx265 |
|---|---:|---:|---:|---:|
| HDR10 | 1,500 | -18.3 %, 0.99838 | -7.9 %, 0.99833 | -13.9 %, 0.99837 |
| HDR10 | 3,000 | -51.6 %, 0.99862 | -7.1 %, 0.99910 | -14.1 %, 0.99914 |
| another, 8 bits | 1,500 | -8.2 %, 0.99398 | -8.2 %, 0.99398 | -11.8 %, 0.99381 |
| another, 8 bits | 3,000 | -13.5 %, 0.99571 | -8.2 %, 0.99575 | -10.7 %, 0.99563 |
| F 420, 8 bits | 1,500 | +4.4 %, 0.99782 | +5.3 %, 0.99779 | +17.5 %, 0.99762 |
| F 420, 8 bits | 3,000 | -40.3 %, 0.99800 | -0.2 %, 0.99845 | +22.4 %, 0.99844 |
| A 60, 8 bits | 1,500 | +6.7 %, 0.99694 | +7.7 %, 0.99694 | +9.1 %, 0.99667 |
| A 60, 8 bits | 3,000 | -40.1 %, 0.99727 | +2.0 %, 0.99817 | +6.6 %, 0.99843 |
| A 330, 8 bits | 1,500 | -10.2 %, 0.99638 | -10.2 %, 0.99638 | -17.4 %, 0.99544 |
| A 330, 8 bits | 3,000 | -41.5 %, 0.99750 | -17.8 %, 0.99814 | -22.0 %, 0.99808 |

HDR10 at 1.5 Mbit/s loses there: 13 % more bits than before for 0.15 dB less, as the bits an easy scene
saves would have gone to a hard one later. A longer wait mends that and leaves up to 40 % of 3 Mbit/s
unspent on the excerpts.

## The buffer

A model of a decoder's buffer (H.265, annex C) never came under 22 % of its size on the clips of 30
seconds with two seconds of buffer, or 25 % on the excerpts.

How much finer a quantiser may be depends on the buffer. Going finer is a gamble that the scene stays
easy, and one second of buffer doesn't outlast losing it: with it two excerpts lost 3 dB of SSIM at 1.5
and 3 Mbit/s as a fade came in. So the finest is 10 with one second, as before, and everything there is
from two. With one second the HDR10 clip still leaves 25 % of 1.5 Mbit/s unspent, and libx265 12 %. With
one and a half it is 12 % and 11, and at the same bits as before SSIM is 0.04 to 0.35 dB lower on four
clips and 0.55 on HDR10.

## Time

`pieria transcode` against ffmpeg with libx265, at 544 lines and 1.5 Mbit/s, with the method and the
low-power x86-64 machine of `2026-12-28-hevc-transcode.md`, medians of two runs. Pieria is asked for as many
times the rate as gives libx265's bytes. Pieria's figure first:

| Job | Asked for | Bytes | Wall (s) | Ratio | Processor (s) | Peak (MiB) | First segment (s) | SSIM |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| HDR10 kept, before | 1.26 | 1.00 | 30.1 / 35.2 | 0.86 | 118.4 / 133.1 | 178 / 467 | 9.01 / 9.96 | 0.9954 / 0.9953 |
| HDR10 kept, now | 1.00 | 1.01 | 31.7 / 35.4 | 0.89 | 124.1 / 133.3 | 173 / 469 | 8.20 / 10.00 | 0.9953 / 0.9953 |
| 8 bits, before | | | 25.8 / 27.6 | 0.94 | 101.4 / 103.3 | 115 / 338 | 7.03 / 7.43 | 0.9940 / 0.9938 |
| 8 bits, now | 1.03 | 1.00 | 26.1 / 27.7 | 0.94 | 102.3 / 103.3 | 116 / 338 | 7.10 / 7.43 | 0.9940 / 0.9938 |

HDR10 at the same bytes takes 5 % longer than before, and 11 % less than libx265.

## What was checked

- 33 streams at 0.1 to 20 Mbit/s and 8 and 10 bits: ffmpeg decoded each without a warning to the
  encoder's own reconstruction, and 1, 2 and 7 threads gave the same bytes. The same again with twice
  the cap and buffer.
- Eight streams at constant quantisers and qualities, with a cap and without, are the bytes they were.
