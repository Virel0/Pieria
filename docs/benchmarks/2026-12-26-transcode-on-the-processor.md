# `transcode` on the processor alone, 2026-12-26

`pieria transcode --api cpu --encoder cpu` (`docs/decisions/transcode.md`) against the host's
libx264 command, both without a GPU. On films it takes 8 to 28 % longer than ffmpeg, on a synthetic
clip full of cuts 30 to 39 %, with at most about half the memory, so it misses the speed rule. The
larger part of what is missing on the H.264 film to 720 rows is its decoding, not the encoder.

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
