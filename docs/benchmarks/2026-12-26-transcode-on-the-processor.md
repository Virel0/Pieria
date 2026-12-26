# `transcode` on the processor alone, 2026-12-26

`pieria transcode --api cpu --encoder cpu` (`docs/decisions/transcode.md`) against the host's
libx264 command, both without a GPU. On films it takes 8 to 28 % longer than ffmpeg, on a synthetic
clip full of cuts 30 to 39 %, with at most about half the memory, so it misses the speed rule. The
larger part of what is missing on the H.264 film to 720 rows is its decoding, not the encoder.
Where HDR is tone-mapped it is 6 to 29 % faster than ffmpeg ("Tone mapping and subtitles").
Later sections have what has changed since: films at their own size are now level with ffmpeg.

## Method

**Machine.** The low-power x86-64 machine (4 cores, SSE4.2) of
`docs/observations/vaapi-encode.md`. Pieria built for `x86_64-unknown-linux-gnu`, release, in
`rust:1.99-slim-trixie`. ffmpeg is n9.1. One job ran at a time with nothing else on the machine.

**Jobs.** 60 s, 1,440 pictures, in ten MPEG-TS segments of 6 s, no audio. ffmpeg's command is the
host's: `-c:v libx264 -preset veryfast -profile:v high -b:v B -maxrate B -bufsize 2B
-force_key_frames expr:gte(t,n_forced*6)`, with `scale=-2:720,format=yuv420p` where it scales.
Pieria's is `--encoder cpu --api cpu --rate-control cbr --bitrate B`, which has the same cap and
buffer. B is 3 Mbit/s at 720 rows and 6 at 1080. Both used their default threads and wrote every
picture. The clip with cuts is clip D of `bench/h264_speed.py`, its first 210 pictures over and over
for 50 s (1,500 pictures) in H.264 at 23 Mbit/s, converted at 5 and 10 Mbit/s.

**Figures.** Times are the fastest of three runs, processor time is user plus system, memory the
highest peak of the three.

## Results

| Job | | Wall (s) | Processor (s) | Peak memory (MiB) |
|---|---|---:|---:|---:|
| H.264 1920x1080, to 720 rows | Pieria | 24.32 | 95.9 | 131 |
|  | ffmpeg | 19.04 | 73.8 | 303 |
| H.264 1920x1080 | Pieria | 36.50 | 144.3 | 196 |
|  | ffmpeg | 31.59 | 122.4 | 462 |
| H.265 1920x1080 in 10 bits, to 720 rows | Pieria | 26.36 | 103.6 | 131 |
|  | ffmpeg | 24.43 | 95.7 | 312 |
| Cuts, H.264 1920x1080, to 720 rows | Pieria | 25.43 | 99.4 | 157 |
|  | ffmpeg | 18.33 | 68.4 | 311 |
| Cuts, H.264 1920x1080 | Pieria | 34.26 | 135.3 | 228 |
|  | ffmpeg | 26.32 | 97.1 | 470 |

The three walls of a job were within 0.6 % of each other, but for one ffmpeg run 3 % off.

## Where the time goes

Processor seconds by thread, from an earlier build with the same code for this machine, and of
each decoder alone:

| Job | | Decoding | Scaling | Encoding |
|---|---|---:|---:|---:|
| H.264, to 720 rows | Pieria | 29 | 7 | 60 |
|  | ffmpeg | 13 | 6 | 54 |
| H.265 in 10 bits, to 720 rows | Pieria | 36 | 7 | 62 |
|  | ffmpeg | 29 | 7 | 59 |

- **H.264 decoding** takes 2.3 times ffmpeg's: 28.5 s alone against 12.6. That is 16 of the 22 s
  between the two jobs. H.265's is 35.8 s against 29.5.
- **Encoding** takes about a tenth more than libx264.
- **Scaling** costs what ffmpeg's does. A picture to 720 rows takes 4.6 ms with SSE4.1 and 34.7
  without from 8 bits, 5.0 and 45.7 from 10. On aarch64 it takes 1.8 ms against 13.6.
- Decoding and scaling are estimates to a second or so: they share the thread that reads.

## Threads

H.264 to 720 rows with other numbers of threads, the faster of two runs. The defaults here are four
for the encoder and as many as are free for the decoder:

| Encoder | Decoder | Wall (s) | Processor (s) | Peak memory (MiB) |
|---:|---:|---:|---:|---:|
| default | default | 24.15 | 95.1 | 129 |
| 4 | 1 | 33.01 | 87.9 | 97 |
| 4 | 2 | 24.17 | 95.2 | 112 |
| 4 | 3 | 24.19 | 95.4 | 115 |
| 4 | 8 | 24.19 | 95.2 | 153 |
| 3 | default | 24.24 | 91.8 | 130 |
| 6 | default | 25.22 | 99.5 | 133 |
| 8 | default | 25.78 | 101.7 | 135 |

The defaults keep four cores 98 % busy, so only less work makes the job faster.

## The buffer and a later run

Each job with `cbr` and with `vbr`, read back with ffprobe: a decoder's buffer of two seconds, nine
tenths full at the start and filled at the cap, never held less than 9.3 % over the whole run with
`cbr` and 83 % with `vbr`. The rates came out 3 to 7 % under what was asked. Every segment starts
with a key picture that is its first in the order shown, and holds all of its pictures. A run from
the fifth segment on gave the same times, and played after the first run's four segments in one
playlist as each segment does alone, with every picture evenly spaced.

## Quality at these rates

Against the source, scaled by ffmpeg's filter where the job scales, which favours ffmpeg's
pictures. SSIM is of all planes:

| Job | Rate (kbit/s) | SSIM | VMAF |
|---|---:|---:|---:|
| H.264, to 720 rows: Pieria | 2860 | 0.9936 | 96.3 |
| ffmpeg | 2843 | 0.9946 | 96.1 |
| H.264 at its size: Pieria | 5562 | 0.9955 | 97.1 |
| ffmpeg | 5521 | 0.9969 | 97.0 |
| H.265 in 10 bits, to 720 rows: Pieria | 2843 | 0.9927 | 96.4 |
| ffmpeg | 2814 | 0.9935 | 95.8 |
| Cuts, to 720 rows: Pieria | 5082 | 0.9807 | 91.6 |
| ffmpeg | 4596 | 0.9788 | 91.5 |
| Cuts, at its size: Pieria | 10051 | 0.9830 | 91.5 |
| ffmpeg | 8945 | 0.9812 | 89.2 |

## Tone mapping and subtitles

A later build, on the same machine and by the same method. Runs alternated between the two tools, and
the fastest of two or three counts. The HDR clips are the 10-bit ones with their headers changed
to say BT.2020 and PQ: 60 s at 1920x1080 and 30 s at 3840x2160, both at 24 pictures a second.
ffmpeg tone-maps with the host's filters for a server without a GPU,
`zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv`
after `scale`. It draws text with `subtitles` and lays picture subtitles over with `overlay`.

| Job | | Wall (s) | Processor (s) | Peak memory (MiB) |
|---|---|---:|---:|---:|
| PQ 1920x1080, to 720 rows | Pieria | 28.69 | 111.7 | 137 |
|  | ffmpeg | 40.39 | 157.1 | 375 |
| the same without tone mapping | Pieria | 26.21 | 102.9 | 129 |
|  | ffmpeg | 24.56 | 96.1 | 327 |
| PQ 3840x2160, to 1080 rows | Pieria | 39.17 | 151.8 | 365 |
|  | ffmpeg | 51.95 | 203.7 | 782 |
| PQ 3840x2160, to 720 rows | Pieria | 30.12 | 116.3 | 299 |
|  | ffmpeg | 32.05 | 125.2 | 577 |
| Dolby Vision profile 5, 1920x1080, to 720 rows | Pieria | 45.56 | 168.3 | 127 |
| H.264 1920x1080, to 720 rows, two lines of text | Pieria | 24.12 | 94.5 | 135 |
|  | ffmpeg | 19.33 | 75.4 | 311 |
| the same without text | Pieria | 24.02 | 94.5 | 128 |
|  | ffmpeg | 19.16 | 74.2 | 304 |
| H.264 1920x1080, picture subtitles (PGS) | Pieria | 36.64 | 144.6 | 198 |
|  | ffmpeg | 33.38 | 129.1 | 521 |
| the same without | Pieria | 36.25 | 143.1 | 194 |
|  | ffmpeg | 31.66 | 122.7 | 468 |

- **Tone mapping** makes the 1080p job 2.5 s longer, where ffmpeg's filters add 15.8 s, so these jobs
  are faster than ffmpeg's though decoding and encoding aren't yet. 4K to 1080 rows runs slower than
  it plays, in both.
- **Subtitles** add 0.1 s to the 720-row job and 0.4 s to the other; ffmpeg's add 0.2 and 1.7. The text stays for 3 s a line and the bitmaps for 1 to 1.5.
- **Dolby Vision profile 5** has nothing beside it: this ffmpeg lacks the filter the host uses for
  it, and its other chain refuses the stream. The clip is synthetic, an ordinary one with an RPU
  of third-order regression for both chroma channels in every picture, about the most
  work one can ask for.
  It takes 39 ms of processor time more for a picture than PQ does, and is still faster than it
  plays.

## Without the copies around the scaler

The scaler reads its rows from the decoder's own pictures, and hands what it makes to the encoder in
the same buffer ([processor-scaling.md](../decisions/processor-scaling.md)). Each build, without and
with this, was made three times, with the compiler's default alignment, with functions aligned to 64
bytes and with blocks aligned to 32, and each binary ran once, in turn. The means of the three:

| Job | Wall before (s) | after | Processor before (s) | after | Peak memory before (MiB) | after |
|---|---:|---:|---:|---:|---:|---:|
| H.264 1920x1080, to 720 rows | 24.45 | 23.94 | 95.3 | 93.8 | 130 | 126 |
| H.265 1920x1080, 10 bits, to 720 rows | 26.78 | 26.26 | 103.9 | 102.6 | 129 | 122 |
| H.264 with many cuts, to 720 rows | 25.97 | 25.92 | 99.5 | 98.5 | 152 | 147 |
| H.264 1920x1080, at its own size | 37.44 | 37.56 | 145.7 | 145.7 | 191 | 192 |
| PQ 3840x2160, to 1080 rows | 40.16 | 40.15 | 153.4 | 152.5 | 364 | 363 |

- **Scaled jobs** take 1 to 2 % less processor time, and 4K with tone mapping 0.5 %, which one run a
  binary can't tell from noise. Two of the five are shorter by the clock.
- **At its own size** the runs of one build lay up to 2.2 s apart. Three more rounds, alternating
  between the two builds of default alignment, gave 36.96 s before and 36.57 after, the later build
  ahead in each round.
- **The copy looked dearer than it was**: for 4K it took 11.5 s of the 152 s of processor time in a
  build that timed it. The scaler now reads the picture from memory itself, which is probably where
  most of that time went.

## With fewer comparisons in the scaler's loops

The compiler kept two comparisons for each row and block in the loop that filters down, as it
couldn't tell that no row ends early. The rows are now cut to one length first
([processor-scaling.md](../decisions/processor-scaling.md)). The bytes are the same.

Where the first job's processor time went, in seconds, from a sample every millisecond, the means of
three runs before and three after:

| | Before | After |
|---|---:|---:|
| Filtering down | 3.45 | 2.09 |
| Filtering across | 2.23 | 2.11 |
| The scaler's other work | 0.94 | 0.95 |

The scaler alone, bicubic, milliseconds a picture, the means of three runs on x86-64 and on aarch64,
which was shared with other work:

| Pictures | x86-64 before | after | aarch64 before | after |
|---|---:|---:|---:|---:|
| 1920x1080 to 1280x720, 8 bits | 4.19 | 3.27 | 1.18 | 1.15 |
| 1920x1080 to 1280x720, 10 bits | 4.58 | 3.67 | 1.20 | 1.18 |
| 3840x2160 to 1920x1080, 10 bits | 15.68 | 12.16 | 4.66 | 4.44 |
| 1280x720 to 1920x1080, 8 bits | 5.03 | 4.27 | 1.37 | 1.33 |

Whole jobs on x86-64, in seconds:

| Job | Wall before | after | Processor before | after |
|---|---:|---:|---:|---:|
| H.264 1920x1080, to 720 rows, default layout | 22.65 | 21.64 | 89.3 | 85.3 |
| the same, functions aligned to 64 bytes | 22.25 | 21.89 | 87.8 | 86.5 |
| H.265 1920x1080, 10 bits, to 720 rows | 25.18 | 24.59 | 99.3 | 97.0 |
| PQ 3840x2160, to 1080 rows | 38.25 | 38.10 | 148.3 | 148.1 |

- **The first job's gain in the scaler is 1.5 s.** With the default layout the decoder and the
  encoder, which didn't change, took 2 s less as well, and with the other layout nothing of the
  kind, so that is only where their code lies.
- **4K with tone mapping gains nothing** that these runs show: scaling is a small part of it.
- The jobs write the same segments as before, byte for byte.

## With pictures handed over, not copied

A picture that keeps its size is now read by the encoder where the decoder has it, and one that is
scaled is kept in the buffer it was made in, with Cb and Cr apart all the way
([processor-scaling.md](../decisions/processor-scaling.md)). Before, chroma was put in turns and
taken apart again, and the encoder copied each picture. The means of three runs in turn, memory the
highest of the three. The first two jobs keep their size:

| Job | | Wall (s) | Processor (s) | Peak memory (MiB) |
|---|---|---:|---:|---:|
| H.264 film, 1920x1080 | before | 32.38 | 127.6 | 205 |
|  | after | 31.51 | 124.6 | 201 |
|  | ffmpeg | 31.96 | 123.8 | 464 |
| H.264 animation, 120 s | before | 59.44 | 234.0 | 179 |
|  | after | 57.95 | 229.0 | 169 |
|  | ffmpeg | 59.10 | 228.6 | 460 |
| H.264 film, to 720 rows | before | 20.99 | 82.5 | 127 |
|  | after | 20.62 | 81.0 | 126 |
|  | ffmpeg | 19.54 | 74.9 | 305 |

- **At their own size** both jobs are now 1 to 2 % faster than ffmpeg by the clock, with as much
  processor time or up to 1 % more. The film to 720 rows still takes 6 % longer.
- **What each part saves**, from one binary that could do either: for the film at its own size,
  1.2 s of processor time for keeping the buffer and 2.0 s more for reading the decoder's picture.
  To 720 rows, 0.7 s for keeping the buffer and making Cb and Cr apart, and 1.0 s for lending the
  scaler the decoder's rows.

No other job got slower. These are the means of two runs, or three for PQ, from a build with the same
code before some functions moved to other files; the last row is from the binary that could do either:

| Job | Wall before (s) | after | Processor before (s) | after | Peak memory before (MiB) | after |
|---|---:|---:|---:|---:|---:|---:|
| PQ 3840x2160, to 1080 rows | 34.25 | 33.76 | 132.9 | 130.9 | 369 | 367 |
| H.265 1920x1080, 10 bits | 34.17 | 33.43 | 135.1 | 132.4 | 196 | 194 |
| H.265 1920x1080, 10 bits, to 720 rows | 21.17 | 20.45 | 82.2 | 80.5 | 128 | 125 |
| H.265 1920x1080, 8 bits, to 720 rows | 19.88 | 19.31 | 77.9 | 76.0 | 102 | 102 |
| H.264 film with subtitles | 32.54 | 31.88 | 127.4 | 125.9 | 203 | 200 |
| H.264 film with subtitles, to 720 rows | 21.02 | 20.56 | 82.2 | 80.6 | 136 | 134 |
| H.265 1920x1080, 8 bits | 33.49 | 32.58 | 131.1 | 128.6 | 170 | 160 |

Every job writes the same segments as before, byte for byte.
