# AV1 decoding on the processor, a first timing, 2026-12-23

`pieria-av1dec`'s first stage against dav1d, to know the distance before the stages that are
meant to close it (`docs/decisions/av1-cpu-decoder.md`). This stage has no threads and no
vector code of its own, so it is compared with dav1d on one thread. The numbers are
provisional: the machine was busy with other work while they were taken.

## Method

Two streams made by SVT-AV1 4.2.0 through ffmpeg from `testsrc2` with noise added
(`noise=alls=8:allf=t`), preset 8, `crf=32`, with the deblocking filter, CDEF and loop
restoration on as the encoder chooses them:

- 720p: 1280 × 720 at 8 bits, 60 frames, 1.2 MB.
- 1080p with grain: 1920 × 1080 at 10 bits, 30 frames, `film-grain=10`, 1.1 MB.

Pieria ran as the crate's example program (`examples/yuv.rs`, a release build), which pushes
each temporal unit to `pieria_av1dec::Decoder` and writes each frame's planes to `/dev/null`;
the crate isn't reached from the `pieria` command yet. dav1d 1.5.4 ran as
`dav1d --threads 1 --muxer yuv -o /dev/null`, which does the same with its vector code. The
1080p stream was also timed with film grain off on both sides. Each command ran 5 times in
turn, the first not counted: the median wall time, with the median processor time in
brackets, and the largest peak memory. Both decoders' frames were checked equal byte for
byte first.

- Desktop-class aarch64, 16 cores. Other work kept the load average between 13 and 15 during
  the runs, so the times may be slower than an idle machine's; the decoders ran in turn,
  under the same load.
- Not measured on x86-64.

## Results

| | 720p, 60 frames | 1080p with grain, 30 frames | 1080p, grain off |
|---|---|---|---|
| Pieria, 1 thread | 1,240 ms (1,230 ms), 59.7 MiB | 2,185 ms (2,170 ms), 102.9 MiB | 1,780 ms (1,780 ms), 92.0 MiB |
| dav1d, `--threads 1` | 120 ms (110 ms), 16.9 MiB | 200 ms (190 ms), 65.8 MiB | 150 ms (150 ms), 59.8 MiB |

Pieria takes about 10 times dav1d's single-threaded time on the 720p stream and 11 to 12
times on the 1080p one, with 3.5 times its peak memory at 720p and 1.6 times at 1080p: 48
frames a second at 720p and 14 at 1080p with grain, on one thread. A sample of the 720p
decode spends about a third of its time in inter prediction's interpolation, a fifth in
CDEF, and a quarter in reading coefficients and the inverse transforms. Film grain costs
Pieria about 13 ms a 1080p frame.

One change was made after the first sample: block prediction filters a whole row tap by tap
where the block lies inside a reference frame of the frame's own size, in place of a sample
at a time with every position clamped. By a sample of a 3.7 s run, the decoder took about
1.7 s of it before (the rest was the example program's own conversion, since made cheaper);
the whole run takes 1.2 s now. Nothing else is tuned: the speed rule
(`docs/decisions/speed-and-memory.md`) isn't met, and isn't asked of this stage.
