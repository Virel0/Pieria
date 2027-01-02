# Deinterlacing against ffmpeg's `bwdif`, 2027-01-01

`transcode --deinterlace marked` (`docs/decisions/deinterlacing.md`) against the host's
`bwdif=mode=send_frame:deint=interlaced`. Its pictures are nearer the truth on average, still logos,
rolling text and repeated pictures among them, and equal film where film was stored as interlaced. Text that
crawls over film comes out worse. On the low-power machine DVD video converts in 0.98 of ffmpeg's
time, and interlaced H.264 at 1920x1080 in 1.02 of it at its own size and 1.23 to 720 rows, where
Pieria's H.264 decoder takes twice ffmpeg's time for it.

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
| The 19 the weights were fitted among | 45.19, 52.15, 0.013 | 43.53, 51.88, 0.029 | 47.86, 53.43, 0.012 |
| 10 other scenes | 40.90, 50.98, 0.050 | 39.08, 49.79, 0.071 | 41.44, 52.34, 0.039 |
| 9 of the first after MPEG-2 at 5 Mbit/s | 44.02, 48.06, 0.008 | 43.30, 48.11, 0.015 | 44.68, 48.37, 0.006 |
| 4 with the bottom field first | 45.51, 54.09, 0.013 | 44.04, 53.67, 0.024 | 46.29, 55.87, 0.010 |

Over nine interlaced clips, VMAF is 95.98 against `bwdif`'s 95.90, its variant that doesn't reward
sharpening 94.34 against 94.14, and SSIM 0.9896 against 0.9877.

**What those averages miss.** Text, logos and repeats are rare in those clips, so they have clips of
their own: letters made for this, by themselves or over 40 pictures each of Sintel, Tears of Steel and
Big Buck Bunny, and the same films with pictures repeated. *Soft* letters have
strokes three lines thick, a logo's one and a half, smoothed down the picture as for interlaced
television; *hard* ones are of one to three lines without any smoothing. Luma's PSNR and comb, with either field first:

| Clips | `bwdif`, top first | `yadif` | Pieria | `bwdif`, bottom first | `yadif` | Pieria |
|---|---|---|---|---|---|---|
| Soft text rolling 1 to 8 lines a picture, 7 speeds | 31.17, 0.638 | 24.15, 0.535 | 32.83, 0.385 | 31.63, 0.640 | 22.87, 0.937 | 33.86, 0.300 |
| Hard text rolling 1 to 6 lines a picture, 9 clips | 17.16, 2.482 | 16.26, 2.584 | 17.26, 2.730 | 17.23, 2.525 | 15.54, 2.844 | 17.35, 2.797 |
| Soft text crawling sideways, 2 speeds | 28.20, 0.716 | 23.68, 0.457 | 33.34, 0.301 | 28.52, 0.699 | 21.45, 1.344 | 33.06, 0.365 |
| Hard text crawling sideways | 18.23, 2.480 | 15.60, 4.191 | 17.53, 3.499 | 18.17, 2.687 | 15.59, 4.266 | 17.56, 3.562 |
| Interlaced text rolling over film, 3 clips | 37.00, 0.192 | 30.48, 0.125 | 37.20, 0.080 | 38.61, 0.134 | 28.48, 0.351 | 38.85, 0.055 |
| Interlaced text crawling at the foot of film, 4 clips | 38.97, 0.039 | 37.00, 0.037 | 38.69, 0.065 | 40.60, 0.043 | 36.25, 0.060 | 39.55, 0.066 |
| Film's own credits, whole pictures, 3 clips | 37.14, 0.196 | 30.90, 0.121 | 37.65, 0.107 | 38.24, 0.141 | 28.82, 0.355 | 39.12, 0.065 |
| Still logo over motion, soft, 3 clips | 45.27, 0.015 | 43.13, 0.030 | 46.17, 0.011 | 45.31, 0.015 | 43.23, 0.030 | 46.33, 0.011 |
| Still logo over motion, hard, 4 clips | 42.51, 0.016 | 40.01, 0.026 | 44.70, 0.012 | 40.84, 0.014 | 39.53, 0.023 | 45.19, 0.010 |
| Repeated pictures, 7 clips | 42.01, 0.351 | 43.77, 0.028 | 47.18, 0.010 | 42.01, 0.351 | 43.80, 0.028 | 47.19, 0.010 |

**Logos.** The rule that tells a logo from text running by was chosen on a logo of letters over three
scenes, drawn in ten ways. It was then checked on another logo, a ring with bars and a slant, over three other
scenes, which no choice was made on. Hard strokes are one line thick, smoothed ones one and a half. Luma's PSNR of the whole picture, `bwdif` then Pieria:

| Logo | Chosen on, top first | bottom first | Checked on, top first | bottom first |
|---|---|---|---|---|
| Hard | 43.26, 45.24 | 42.28, 45.40 | 42.06, 42.50 | 42.11, 42.59 |
| Smoothed | 45.23, 46.07 | 45.21, 46.06 | 42.12, 42.80 | 42.16, 42.85 |
| Fading in and out | 42.56, 44.61 | 42.02, 44.38 | 42.08, 42.70 | 42.11, 42.76 |
| Half transparent | 44.21, 45.34 | 43.92, 45.50 | 42.07, 42.71 | 42.11, 42.82 |
| Half transparent, smoothed | 45.36, 46.37 | 45.33, 46.30 | 42.13, 42.81 | 42.18, 42.86 |
| Dark | 44.43, 46.03 | 44.05, 46.00 | 42.09, 42.78 | 42.13, 42.83 |
| With noise added | 38.69, 40.46 | 38.03, 40.51 | 39.32, 39.99 | 39.34, 40.02 |
| Over a still picture that starts to move | 44.45, 46.65 | 43.74, 46.85 | 45.87, 47.11 | 45.91, 47.21 |
| Hard, after MPEG-2 | 40.30, 42.15 | 39.76, 42.15 | 40.32, 40.65 | 40.33, 40.71 |
| Smoothed, after MPEG-2 | 41.99, 42.44 | 41.98, 42.43 | 40.37, 40.87 | 40.39, 40.89 |

No clip of these sixty is under `bwdif` with either field first. Text that nothing was chosen on:

| Clips | `bwdif`, top first | Pieria | `bwdif`, bottom first | Pieria |
|---|---|---|---|---|
| Soft text crawling, 2 speeds | 35.54, 0.117 | 38.58, 0.052 | 36.12, 0.116 | 39.59, 0.052 |
| Hard text crawling | 21.41, 3.076 | 22.84, 1.712 | 21.33, 3.166 | 22.67, 1.958 |
| Soft text rolling | 31.34, 0.227 | 34.37, 0.382 | 31.33, 0.227 | 34.35, 0.381 |
| Hard text rolling | 19.29, 2.701 | 20.44, 3.268 | 19.31, 2.697 | 20.39, 3.250 |
| A word that crosses a still picture | 38.27, 0.054 | 38.38, 0.044 | 38.78, 0.052 | 39.01, 0.042 |

**Where it is behind:**

- **Text that crawls over film** keeps the whole picture from being taken for film: 0.28 dB under with the
  top field first and 1.05 with the bottom one, and 1.8 on the worst clip. `bwdif` finds more of the film's
  lines again. Taking what stood still for one picture as a logo gains a ticker 1.0 dB in one field order
  and nothing in the other, and costs text crawling over film 4.4 to 4.6.
- **Text that rolls by one line a picture**, half a line a field: 0.8 dB under for soft and 0.6 to
  1.4 for hard letters. The other speeds are above, or at most 0.2 under.
- **Text that rolls by two lines a picture over film**: 1.0 to 1.1 dB under over Big Buck Bunny, and 0.6 to
  1.0 over on the other two films.
- **Hard text that crawls:** 0.6 to 0.7 dB under on one of the two clips. Where hard letters move, more
  combing is left too.
- **The first pictures of a segment with a hard logo.** What stands still is told after two to four
  pictures, so until then the strokes one line thick are filtered. On one clip, which fades in from black with four
  pictures alike, they are dimmer for the first three: within the logo's own box that clip is 10 to 12 dB
  under `bwdif`, 7 to 8 after MPEG-2, up to 5.6 half transparent and 2.5 to 3.5 where the logo fades in,
  though none of them over the whole picture.
- Luma is level with `bwdif` on one scene of Sintel and on the test pattern (0.01 and 0.03 dB over). On every other
  clip of the first table it is further above.
- On a still with much noise, and on a noisy film, a little more combing is left than `bwdif` leaves
  (0.057 against 0.042, 0.025 against 0.017), at a higher PSNR.

## Speed

**Jobs.** 48 s of MPEG-2 at 720x576 and 24 s of H.264 at 1920x1080 in MBAFF frames, made from Tears of
Steel, to H.264 in segments of 6 s: `libx264 -preset veryfast` at 3 Mbit/s (6 at 1080 rows) against
`--encoder cpu --rate-control cbr` at the same. Everything ran on the processor, in turns: medians of
three runs each on x86-64, five for 576i, and seven on arm64.

| Low-power x86-64, 4 cores | ffmpeg | Pieria | Of ffmpeg's time |
|---|---|---|---|
| 576i | 7.01 s, 140 MiB | 6.89 s, 55 MiB | 0.98 |
| 1080i to 720 rows | 9.81 s, 305 MiB | 12.09 s, 159 MiB | 1.23 |
| 1080i | 16.17 s, 467 MiB | 16.46 s, 221 MiB | 1.02 |
| 576i, left woven | 6.25 s, 139 MiB | 6.19 s, 52 MiB | 0.99 |
| 1080i to 720 rows, left woven | 8.87 s, 297 MiB | 10.38 s, 145 MiB | 1.17 |

| arm64, 16 cores, under other load | ffmpeg | Pieria | Of ffmpeg's time |
|---|---|---|---|
| 576i | 0.88 s, 157 MiB | 0.67 s, 73 MiB | 0.76 |
| 1080i to 720 rows | 1.26 s, 464 MiB | 1.38 s, 255 MiB | 1.10 |
| 1080i | 2.06 s, 798 MiB | 1.84 s, 358 MiB | 0.89 |

- **The 1080i jobs wait for the decoder.** On the x86-64 machine, decoding that H.264 alone takes
  18.9 s of processor time against ffmpeg's 9.7, 9.2 more. The whole job to 720 rows takes 44.9
  against 37.6, 7.3 more, so all the rest of it takes less than ffmpeg's.
- **Deinterlacing adds** 4.1 s of processor time to that job's 600 pictures and ffmpeg's filter 3.9. To the
  576i job's 1,200 it adds 2.7 and ffmpeg's 3.1.
- **The filter itself** takes 6.1 ms a picture of 1920x1080 on one thread there and 1.1 ms one of
  720x576. What it makes goes to the encoder in the buffer it was made in, without a copy.
- **Vector code.** The plain twins take 118 and 24 ms there. On arm64, 1920x1080 takes 1.6 ms with NEON
  and 27 without.
- **10 bits** have no vector code, and take as long as the plain twins.

**With a GPU's encoder** (`--encoder vaapi`, the pictures still decoded and made whole on the
processor), one run each on the x86-64 machine at the same rates:

| Job | H.264 | H.265 |
|---|---|---|
| 576i, 48 s | 2.65 s, 55 MiB | 2.65 s, 64 MiB |
| 1080i, 24 s | 8.01 s, 145 MiB | 8.08 s, 193 MiB |

Every picture came out, whole, and the kernel's log stayed clean.

**Progressive H.264** keeps the GPU's decoder with the option given: 24 s of 1920x1080 to 720 rows came
out byte for byte as without it, decoded and encoded through VA-API, in 2.38 s either way.

## Two threads for each step, and the H.264 decoder since

The same 1080i jobs on the low-power x86-64 machine, once the decoder read MBAFF's macroblocks ahead and
wrote intra blocks once (`2027-01-01-h264-cpu-interlaced.md`, `2027-01-01-h264-cpu-features.md`).
Medians of five runs in turns with ffmpeg's:

| Job | ffmpeg | Pieria | Of ffmpeg's time |
|---|---|---|---|
| 1080i to 720 rows | 9.81 s, 302 MiB | 11.23 s, 158 MiB | 1.14 |
| 1080i | 16.22 s, 451 MiB | 15.98 s, 226 MiB | 0.99 |
| 1080i to 720 rows, left woven | 8.82 s, 297 MiB | 9.71 s, 145 MiB | 1.10 |

With that decoder, a picture was still made whole and scaled on one thread on four processors, and the
job to 720 rows kept 3.6 of them busy. Other counts, medians of three, ffmpeg at 9.80 s:

| Threads to make whole, to scale | To 720 rows | Processor time | At its size |
|---|---|---|---|
| 1, 1 | 11.76 s | 42.27 s | 15.99 s |
| 2, 1 | 11.42 s | 42.68 s | 16.00 s |
| 3, 1 | 11.38 s | 42.97 s | 16.03 s |
| 2, 2 | 11.28 s | 42.98 s | 16.04 s |
| 3, 2 | 11.23 s | 43.23 s | 16.02 s |

Two each is what `transcode` takes now; a third gave no more than runs differ by. Without `--deinterlace`, two
threads to scale on made the jobs to 720 rows slower (9.87 s for 9.79, and 8.74 for 8.71), so those keep one.
Both 1080i jobs put out the same bytes as before.
