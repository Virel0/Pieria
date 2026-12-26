# MP3, AC-3 and DTS out of AVI, transport and program streams, 2026-12-25

The low-power x86-64 machine (4 cores, SSE4.2, no AVX) took 0.2 to 0.5 s longer over 20 minutes of
sound in AVI than over the same sound as a raw file, which put MP3 and DTS to PCM behind ffmpeg.

## Cause

Frames that run together are decoded from a buffer that holds 64 KiB past the frame being decoded.
Each time bytes came in, those done with were let go of by moving all the others to the front. A raw
file comes in 64 KiB at a time, so that cost one move for each. AVI hands over a chunk at a time, often
one frame: 112,500 of them in the DTS file, so about 7 GB moved for 115 MB of sound. Transport and
program streams go through the same buffer with their packets. Matroska and MP4 don't.

The bytes done with are now let go of once there are as many as bytes still held, or where the limits
leave no more room, so no byte is moved more than about once. The buffer holds up to about 128 KiB.

A sampling profile gave too few samples to show the move. The cause is taken from the builds, which
differ in that function alone, and from a test that counts the bytes moved: 53 for each byte fed in before,
at most one after.

## Results

The sound of `2026-12-25-audio-decode-speed.md`; beside it in AVI, 320x180 video at 500 kbit/s. `pieria pcm`
and `pieria convert --to flac` against ffmpeg 9.1, at default threads, glibc builds. Medians of 6 runs taking
turns: wall time, processor time in brackets; the largest peak memory.

| Job | Before | After | ffmpeg | Peak: before / after / ffmpeg |
|---|---|---|---|---|
| AVI, MP3 to PCM | 1.77 s (2.42) | 1.60 s (2.25) | 1.57 s (2.73) | 11.4 / 11.5 / 58.7 MiB |
| AVI, AC-3 to PCM | 1.56 s (2.24) | 1.43 s (2.11) | 1.71 s (2.63) | 11.2 / 11.5 / 59.0 MiB |
| AVI, DTS to PCM | 2.93 s (3.59) | 2.55 s (3.20) | 2.87 s (5.74) | 12.9 / 13.6 / 59.0 MiB |
| AVI, MP3 to FLAC | 3.22 s (9.64) | 3.17 s (9.40) | 3.90 s (6.42) | 17.9 / 18.4 / 63.3 MiB |
| AVI, AC-3 to FLAC | 3.20 s (9.37) | 3.21 s (9.23) | 3.77 s (6.26) | 18.7 / 18.4 / 63.7 MiB |
| AVI, DTS to FLAC | 3.67 s (10.84) | 3.43 s (10.42) | 4.25 s (9.63) | 18.6 / 18.1 / 65.7 MiB |
| Transport stream, MP3 to PCM | 1.58 s (2.24) | 1.54 s (2.20) | 1.60 s (2.68) | 10.7 / 10.5 / 55.9 MiB |
| Transport stream, AC-3 to PCM | 1.52 s (2.19) | 1.41 s (2.07) | 1.74 s (2.66) | 10.7 / 10.7 / 54.0 MiB |
| Transport stream, DTS to PCM | 2.62 s (3.27) | 2.45 s (3.10) | 2.89 s (5.72) | 10.5 / 10.6 / 57.0 MiB |
| Program stream, AC-3 to PCM | 1.52 s (2.20) | 1.41 s (2.09) | 1.69 s (2.61) | 10.6 / 10.8 / 52.9 MiB |
| Program stream, DTS to PCM | 2.62 s (3.27) | 2.42 s (3.08) | 2.83 s (5.69) | 10.7 / 10.9 / 55.4 MiB |
| Raw, MP3 to PCM | 1.53 s (2.19) | 1.53 s (2.18) | 1.55 s (2.66) | 9.4 / 9.6 / 55.8 MiB |
| Raw, AC-3 to PCM | 1.39 s (2.07) | 1.39 s (2.06) | 1.69 s (2.59) | 9.8 / 9.8 / 54.6 MiB |
| Raw, DTS to PCM | 2.42 s (3.08) | 2.41 s (3.07) | 2.81 s (5.67) | 9.7 / 9.9 / 56.1 MiB |
| Matroska, MP3 to PCM | 1.56 s (2.21) | 1.55 s (2.20) | 1.55 s (2.66) | 10.3 / 10.5 / 55.1 MiB |
| Matroska, AC-3 to PCM | 1.40 s (2.07) | 1.40 s (2.07) | 1.70 s (2.57) | 10.3 / 10.2 / 53.3 MiB |
| Matroska, DTS to PCM | 2.44 s (3.09) | 2.45 s (3.11) | 2.82 s (5.37) | 10.8 / 10.1 / 55.0 MiB |

## What's left

MP3 to PCM from AVI is still 2 % behind ffmpeg: 1.61 s against 1.57 s over 15 runs, where the raw file takes
1.53 s. Of those 0.08 s, 0.04 s is time in the system, for a read for each of 50,000 chunks. 0.01 s is
the index, which the probe and the decoder each read. Reading ahead over the pictures would save part of
the first only where the video is as small as here.
Beside 1280x720 video at 4 Mbit/s it's 1 % behind: 1.61 s against 1.59 s, and 1.78 s before.
