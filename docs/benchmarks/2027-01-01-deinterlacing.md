# Deinterlacing against ffmpeg's `bwdif`, 2027-01-01

`transcode --deinterlace marked` (`docs/decisions/deinterlacing.md`) against the host's
`bwdif=mode=send_frame:deint=interlaced`. Its pictures are nearer the truth on average, rolling text
and repeated pictures among them, and equal film where film was stored as interlaced. Still logos with
hard strokes one line thick, and text that crawls over film, come out worse. On the low-power machine
DVD video converts 3.6 % slower than with ffmpeg, just past the 3 % the speed rule allows. Interlaced
H.264 at 1920x1080 converts 6 to 27 % slower there, because Pieria's H.264 decoder takes twice
ffmpeg's time for it.

## Quality

**Clips.** 30 to 121 pictures each of Sintel, Big Buck Bunny and Tears of Steel, freely licensed, and of
stills panned and turned by parts of a sample, a test pattern and added noise. Every second picture's
lines were put between every other's, so that each interlaced picture's truth is known: the whole
picture at the moment of its first field. `film` clips hold both fields of one moment, `tele` ones a
telecine's 3:2 pattern. ffmpeg 9.0.2 ran `bwdif` and `yadif` on the same bytes, one picture out for each.

PSNR in dB, luma and chroma, each counted as 60 at most; *comb* is how much more lines stand out from
their neighbours than the truth's do, so lower is better. Each clip's first and last picture are left
out of all three.

| Clips | `bwdif` | `yadif` | Pieria |
|---|---|---|---|
| The 19 the weights were fitted among | 45.19, 52.15, 0.013 | 43.53, 51.88, 0.029 | 47.55, 53.43, 0.013 |
| 10 other scenes | 40.90, 50.98, 0.050 | 39.08, 49.79, 0.071 | 41.26, 52.34, 0.042 |
| 9 of the first after MPEG-2 at 5 Mbit/s | 44.02, 48.06, 0.008 | 43.30, 48.11, 0.015 | 44.55, 48.37, 0.007 |
| 4 with the bottom field first | 45.51, 54.09, 0.013 | 44.04, 53.67, 0.024 | 46.14, 55.87, 0.011 |

Over nine interlaced clips, VMAF is 96.40 against `bwdif`'s 95.90, its variant that doesn't reward
sharpening 94.20 against 94.14, and SSIM 0.9893 against 0.9877.

**What those averages miss.** Text, logos and repeats are rare in those clips, so they have clips of
their own: letters made for this, by themselves or over 40 pictures each of Sintel, Tears of Steel and
Big Buck Bunny, and the same films with pictures repeated. *Soft* letters have
strokes three lines thick, a logo's one and a half, smoothed down the picture as for interlaced
television; *hard* ones are of one to three lines without any smoothing. Luma's PSNR and comb, with either field first:

| Clips | `bwdif`, top first | `yadif` | Pieria | `bwdif`, bottom first | `yadif` | Pieria |
|---|---|---|---|---|---|---|
| Soft text rolling 1 to 8 lines a picture, 7 speeds | 31.17, 0.638 | 24.15, 0.535 | 32.56, 0.542 | 31.63, 0.640 | 22.87, 0.937 | 33.58, 0.450 |
| Hard text rolling 1 to 6 lines a picture, 9 clips | 17.16, 2.482 | 16.26, 2.584 | 17.26, 3.133 | 17.23, 2.525 | 15.54, 2.844 | 17.30, 3.191 |
| Soft text crawling sideways, 2 speeds | 28.20, 0.716 | 23.68, 0.457 | 33.22, 0.370 | 28.52, 0.699 | 21.45, 1.344 | 32.78, 0.499 |
| Hard text crawling sideways | 18.23, 2.480 | 15.60, 4.191 | 17.43, 3.983 | 18.17, 2.687 | 15.59, 4.266 | 17.47, 4.011 |
| Interlaced text rolling over film, 3 clips | 37.00, 0.192 | 30.48, 0.125 | 37.16, 0.187 | 38.61, 0.134 | 28.48, 0.351 | 38.59, 0.119 |
| Interlaced text crawling at the foot of film, 4 clips | 38.97, 0.039 | 37.00, 0.037 | 38.72, 0.066 | 40.60, 0.043 | 36.25, 0.060 | 39.55, 0.069 |
| Film's own credits, whole pictures, 3 clips | 37.14, 0.196 | 30.90, 0.121 | 37.46, 0.147 | 38.24, 0.141 | 28.82, 0.355 | 38.63, 0.123 |
| Still logo over motion, soft, 3 clips | 45.27, 0.015 | 43.13, 0.030 | 45.93, 0.013 | 45.31, 0.015 | 43.23, 0.030 | 45.95, 0.013 |
| Still logo over motion, hard, 4 clips | 42.51, 0.016 | 40.01, 0.026 | 40.70, 0.021 | 40.84, 0.014 | 39.53, 0.023 | 39.53, 0.024 |
| Repeated pictures, 7 clips | 42.01, 0.351 | 43.77, 0.028 | 47.06, 0.011 | 42.01, 0.351 | 43.80, 0.028 | 47.06, 0.011 |

**Where it is behind:**

- **Still logos with hard strokes one line thick** over something that moves: 36.14 dB against
  40.38 on the worst clip, where strokes look doubled, and from 1.7 under to 0.2 over on the three films.
  Two pictures don't always tell such a stroke from crawling letters: weaving wherever a sample and
  those above and below it stand still gained up to 1.0 dB here and lost up to 1.7 on crawling
  text. Smoothed logos are above `bwdif`.
- **Text that crawls over film** keeps the whole picture from being taken for film: 0.25 dB under with the
  top field first and 1.05 with the bottom one. `bwdif` finds more of the film's lines again.
- **Text that rolls by one line a picture**, half a line a field: 1.6 dB under for soft and 0.7 to
  1.5 for hard letters. The other speeds are above, or at most 0.2 under.
- **Hard text that crawls:** 0.8 dB under. Where hard letters move, more combing is left too.
- Luma is 0.17 dB under `bwdif` on one scene of Tears of Steel, 0.02 on another and 0.08 on the test
  pattern. After MPEG-2 the first of these is 0.01 under. On every other clip of the first table it is above.
- On a still with much noise, and on a noisy film, a little more combing is left than `bwdif` leaves
  (0.056 against 0.042, 0.027 against 0.017), at a higher PSNR.

## Speed

**Jobs.** 48 s of MPEG-2 at 720x576 and 24 s of H.264 at 1920x1080 in MBAFF frames, made from Tears of
Steel, to H.264 in segments of 6 s: `libx264 -preset veryfast` at 3 Mbit/s (6 at 1080 rows) against
`--encoder cpu --rate-control cbr` at the same. Everything ran on the processor, in turns: medians of
three runs each on x86-64, nine for 576i, and five on arm64.

| Low-power x86-64, 4 cores | ffmpeg | Pieria |
|---|---|---|
| 576i | 7.02 s, 139 MiB | 7.27 s, 56 MiB |
| 1080i to 720 rows | 9.79 s, 302 MiB | 12.43 s, 158 MiB |
| 1080i | 16.24 s, 465 MiB | 17.17 s, 227 MiB |

| arm64, 16 cores, under other load | ffmpeg | Pieria |
|---|---|---|
| 576i | 0.93 s, 155 MiB | 0.73 s, 74 MiB |
| 1080i to 720 rows | 1.26 s, 465 MiB | 1.37 s, 244 MiB |
| 1080i | 1.94 s, 797 MiB | 1.65 s, 347 MiB |

- **The 576i job** is 1.9 % behind without deinterlacing on either side: 6.42 s against 6.30.
- **The 1080i jobs wait for the decoder.** On the x86-64 machine, decoding that H.264 alone takes
  18.9 s of processor time against ffmpeg's 9.7, and the whole job to 720 rows 46.3 against 37.6.
  Without deinterlacing on either side it is still 21 % behind rather than 27: 10.72 s against 8.87.
- **Deinterlacing itself** takes 6.5 ms a picture of 1920x1080 on one thread there and 1.1 ms one of
  720x576. ffmpeg's filter added 5.8 and 1.2 ms of processor time to decoding alone.
- **Vector code.** The plain twins take 80 and 16 ms there. On arm64, 1920x1080 takes 1.5 ms with NEON
  and 18 without.
- **10 bits** have no vector code, and take as long as the plain twins.

**With a GPU's encoder** (`--encoder vaapi`, the pictures still decoded and made whole on the
processor), one run each on the x86-64 machine at the same rates:

| Job | H.264 | H.265 |
|---|---|---|
| 576i, 48 s | 2.89 s, 55 MiB | 2.89 s, 65 MiB |
| 1080i, 24 s | 8.65 s, 146 MiB | 8.46 s, 191 MiB |

Every picture came out, whole, and the kernel's log stayed clean. In luma and chroma together they are
45.6 to 48.3 dB from what `bwdif` makes of the same source.
