# AV1 on the processor in SVT-AV1's time, 2026-12-31

`2026-12-31-av1-lean2.md` left whole jobs of 8 bits at 1.5 to 1.6 times the wall time of
ffmpeg with SVT-AV1 at preset 10. With pictures in groups of two
(`2026-12-31-av1-between.md`), the live preset's bits weighed (`2026-12-31-av1-weigh.md`) and
what this note adds, they take as long or less: on eight cores with AVX2 and AVX-512, on four
small cores without AVX, and on an aarch64 laptop.

It isn't better at everything. At equal bytes its pictures score a little lower by luma SSIM in
four jobs of five, and on the processor with AVX-512, which SVT-AV1 has code for and Pieria
doesn't, the jobs of 8 bits take 3 to 16 % more processor time: they end as soon because less
of the processor waits. On a machine with fewer cores of that kind they would end later.

## Whole jobs

Each is `transcode` from a file of 720 pictures (30 s, 24 a second) to five segments of
fragmented MP4 with AAC sound, against ffmpeg 8.1.3 with SVT-AV1 4.2.0 at `-preset 10`, the
two turn about, medians of five runs. Pieria / ffmpeg in each column.

**Asked for the same bit rate,** eight cores (sixteen threads) with AVX2 and AVX-512:

| Job | Wall, s | Processor, s | Peak, MiB | Video, MB |
|---|---|---|---|---|
| H.264 to 720 lines, 1.5 Mbit/s | 1.04 / 1.12 | 13.6 / 13.2 | 273 / 841 | 5.28 / 4.22 |
| the same, 3 Mbit/s | 1.17 / 1.18 | 15.1 / 13.4 | 270 / 863 | 10.41 / 8.24 |
| H.264 at its own 1920x818, 3 Mbit/s | 1.19 / 1.18 | 15.0 / 12.7 | 335 / 1,019 | 10.43 / 8.62 |
| 10-bit H.265 to 720 lines, 1.5 Mbit/s | 1.40 / 1.84 | 17.2 / 22.9 | 292 / 1,192 | 5.33 / 3.98 |
| HDR10 to 544 lines, 1.5 Mbit/s | 1.01 / 1.29 | 12.1 / 15.8 | 237 / 837 | 5.25 / 3.87 |

SVT-AV1 gives about a fifth less than it is asked for on this film, and fewer bytes take less
time to code. **At equal bytes,** ffmpeg asked for more until its video had Pieria's (within 3 %):

| Job | Wall, s | Processor, s |
|---|---|---|
| H.264 to 720 lines, 1.5 Mbit/s | 1.03 / 1.13 | 13.6 / 13.2 |
| the same, 3 Mbit/s | 1.16 / 1.20 | 15.0 / 13.6 |
| at its own size, 3 Mbit/s | 1.19 / 1.20 | 14.9 / 12.9 |

**Four small cores without AVX,** two runs. The SVT-AV1 4.2.0 above crashes there unless held
to plain C, with which the jobs took 26 to 46 s; this is the system's ffmpeg with SVT-AV1 4.3.0
and `asm=sse4_1`, the quickest found there. At bytes within 5 %, but for the third job, where
SVT-AV1's video was a tenth smaller:

| Job | Wall, s | Processor, s | Peak, MiB |
|---|---|---|---|
| H.264 to 720 lines, 1.5 Mbit/s | 8.56 / 11.30 | 33.4 / 38.3 | 181 / 699 |
| the same, 3 Mbit/s | 9.60 / 11.64 | 37.4 / 38.7 | 187 / 704 |
| at its own size, 3 Mbit/s | 9.97 / 12.32 | 38.7 / 41.1 | 203 / 802 |
| 10-bit H.265 to 720 lines | 12.16 / 16.25 | 47.3 / 57.1 | 270 / 920 |
| HDR10 to 544 lines | 8.71 / 11.22 | 33.8 / 38.6 | 198 / 709 |

**An aarch64 laptop,** five runs, bytes within 5 %; other work ran beside both:

| Job | Wall, s | Processor, s | Peak, MiB |
|---|---|---|---|
| H.264 to 720 lines, 1.5 Mbit/s | 0.83 / 1.01 | 10.9 / 11.5 | 238 / 903 |
| the same, 3 Mbit/s | 0.94 / 1.06 | 12.0 / 11.7 | 247 / 909 |
| at its own size, 3 Mbit/s | 0.99 / 1.09 | 12.2 / 12.1 | 249 / 1,081 |
| 10-bit H.265 to 720 lines | 1.08 / 1.55 | 13.8 / 19.2 | 310 / 1,168 |
| HDR10 to 544 lines | 0.83 / 1.21 | 10.2 / 14.5 | 238 / 849 |

## The pictures

The same jobs at equal bytes (SVT-AV1's within 4 %, and its more often the larger), against the
source scaled the same way. SVT-AV1's streams differ from run to run, and Pieria's don't.

| Job | VMAF | Luma SSIM |
|---|---|---|
| H.264 to 720 lines, 1.5 Mbit/s | 92.10 / 91.83 | 0.9874 / 0.9891 |
| the same, 3 Mbit/s | 94.20 / 93.62 | 0.9909 / 0.9914 |
| at its own size, 3 Mbit/s | 94.24 / 93.05 | 0.9906 / 0.9910 |
| 10-bit H.265 to 720 lines | 92.94 / 92.85 | 0.9925 / 0.9934 |
| HDR10 to 544 lines | 93.33 / 93.48 | 0.9949 / 0.9947 |

## Where the time was

**Between the frames.** In the job at its own size a frame that others wait for was coded in
2.4 ms on the eight cores, and then 0.95 ms went by before the next one began, 28 % of the job, in which only
the small frames between were at work. The decoder had pictures ready: the thread that codes
waited 4 ms for them in the whole job. It spent some 200 ms of 1,213 copying them into planes of
the encoder's own. Read where the decoder has them, or in the buffer the scaler filled, the
pause is 0.49 ms, and the jobs went from 1.27 to 1.19 s and, to 720 lines, from 1.22 to 1.16 s
and from 1.09 to 1.03 s.

**Threads.** Started and ended for every frame they took a fifteenth of the processor time.
They stay now, and the small frames are coded behind the others on whatever threads those
leave idle, three groups' at most.

**Arithmetic.** Loops of plain Rust compiled a second time for AVX2, the three sums a block
between two frames is searched by in one pass, a part of a prediction from two made from two
rows at a time (2 % of the encoder's time), levels kept only as far as they reach, a grid of a
quarter of the size.

**Tried and dropped,** as no job took less time for it: a coder shared by symbols of 2 to 4
values, sign bits packed among the symbols, the deblocking filter's kernel compiled for AVX2,
blocks and their levels kept from frame to frame and not allocated anew, three groups behind
for two, all threads for the small frames for half of them.

What is left of the pause is setting a frame up and the key pictures. On the processor with
AVX-512 the encoder takes about 60 % of a job's processor time, the H.264 decoder 27 % and the
sound 2 %.

## What was checked

- Each step gave the bytes of the one before it, on x86-64 and aarch64, but for those that
  changed which choices are made, which were scored as the notes above say.
- dav1d, through ffmpeg, decodes 36 streams to the encoder's reconstruction: 8 and 10 bits, with
  groups and without, at preset 5 too, each the same on 1 and on 8 threads.
- The new vector code equals plain Rust in tests, on x86-64 with AVX2 and held to SSE4.1, in
  Miri with AVX2, and in the fuzz target `av1_simd` (438,165 runs). The threads that stay run in
  Miri. `av1_between` codes each sequence a second time from pictures lent, on three threads,
  and compares the bytes.
- Not measured: film with much grain in whole jobs, machines of more than sixteen threads, and
  other film than these two.
