# Deinterlacing against ffmpeg's `bwdif`, 2027-01-01

`transcode --deinterlace marked` (`docs/decisions/deinterlacing.md`) against the host's
`bwdif=mode=send_frame:deint=interlaced`. Its pictures are nearer the truth on average, and equal film
where film was stored as interlaced. DVD video converts 2 % slower than with ffmpeg on the low-power
machine, within the rule. Interlaced H.264 at 1920x1080 converts 5 to 25 % slower there, because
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
| The 19 the weights were fitted among | 45.19, 52.15, 0.013 | 43.53, 51.88, 0.029 | 47.41, 53.25, 0.013 |
| 10 other scenes | 40.90, 50.98, 0.050 | 39.08, 49.79, 0.071 | 41.29, 52.33, 0.042 |
| 9 of the first after MPEG-2 at 5 Mbit/s | 44.02, 48.06, 0.008 | 43.30, 48.11, 0.015 | 44.51, 48.36, 0.007 |
| 4 with the bottom field first | 45.51, 54.09, 0.013 | 44.04, 53.67, 0.024 | 46.23, 55.85, 0.010 |

Over nine interlaced clips, VMAF is 96.31 against `bwdif`'s 95.90, its variant that doesn't reward
sharpening 94.11 against 94.14, and SSIM 0.9893 against 0.9877.

**Where it is behind:**

- Luma is 0.15 dB under `bwdif` on one scene of Tears of Steel, 0.13 on another and 0.08 on the test
  pattern, and level on the first of these after MPEG-2. Everywhere else it is above.
- On a still with much noise, and on a noisy film, a little more combing is left than `bwdif` leaves
  (0.056 against 0.042, 0.027 against 0.017), at a higher PSNR. So it is on two scenes that move fast
  (0.025 against 0.019, 0.065 against 0.062).
- The variant of VMAF that doesn't reward sharpening is 0.85 lower on one scene and 0.56 on another.

## Speed

**Jobs.** 48 s of MPEG-2 at 720x576 and 24 s of H.264 at 1920x1080 in MBAFF frames, made from Tears of
Steel, to H.264 in segments of 6 s: `libx264 -preset veryfast` at 3 Mbit/s (6 at 1080 rows) against
`--encoder cpu --rate-control cbr` at the same. Everything ran on the processor, in turns: medians of
three runs each on x86-64 and five on arm64.

| Low-power x86-64, 4 cores | ffmpeg | Pieria |
|---|---|---|
| 576i | 7.01 s, 139 MiB | 7.16 s, 54 MiB |
| 1080i to 720 rows | 9.82 s, 307 MiB | 12.32 s, 151 MiB |
| 1080i | 16.23 s, 465 MiB | 16.98 s, 222 MiB |

| arm64, 16 cores, under other load | ffmpeg | Pieria |
|---|---|---|
| 576i | 3.09 s (fastest 1.01), 156 MiB | 2.80 s (fastest 0.97), 72 MiB |
| 1080i to 720 rows | 1.49 s, 465 MiB | 1.60 s, 240 MiB |
| 1080i | 2.36 s, 798 MiB | 2.03 s, 348 MiB |

- **The 1080i jobs wait for the decoder.** On the x86-64 machine, decoding that H.264 alone takes
  18.9 s of processor time against ffmpeg's 9.7, and the whole job to 720 rows 45.7 against 37.6.
  Without deinterlacing on either side it is behind by as much: 10.69 s against 8.83.
- **Deinterlacing itself** takes 6.5 ms a picture of 1920x1080 on one thread there and 1.1 ms one of
  720x576. ffmpeg's filter added 5.8 and 1.2 ms of processor time to decoding alone.
- **Vector code.** The plain twins take 78 and 17 ms there. On arm64, 1920x1080 takes 1.5 ms with NEON
  and 18 without.
- **10 bits** have no vector code: 78 ms a picture of 1920x1080 on the x86-64 machine.
