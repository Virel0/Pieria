# DTS Express decoding, 2026-12-19

DTS Express (LBR) took 81 ms to decode a real 12.9 s track where ffmpeg took 33 ms. Profiles on
both machines put most of the time in the tonal part's transform, a 128-line DCT-IV written as
its definition, and on aarch64 about a seventh in the LPC drift estimate, a recursion of 1,024
steps for every code set. The output has to stay as it was, sample for sample and frame for
frame, so only changes that keep every rounding were taken:

- **The DCT-IV's 128 sums side by side.** Each output line is still its 128 products added in
  input order from −0, as `Iterator::sum` adds them, but the input lines are now the outer loop,
  so the compiler runs the sums in vector lanes. On x86-64 they go 32 at a time, which keeps
  them in its 16 vector registers (10 % faster there; on aarch64 all 128 at a time was faster).
- **The drifts in lanes.** Each frame's code sets, at most 9, get their coefficients and drift
  once, before the syntheses, and the drifts' recursions run side by side, each lane doing the
  same arithmetic in the same order. A repeated set is worked out once.
- **Prefix codes through a table.** The time samples' and grid 2 and 3 codes were found by
  comparing strings bit by bit; the next 8 bits now index a table of the code they start with,
  and longer codes are read bit by bit against the codes as numbers.
- **Residual levels through a table** of their 256 amplitudes, and each subband's levels worked
  out a row at a time.
- **No allocation per frame** in the LBR decoder: tones go straight into the spectra, where a
  vector held them first. The DTS-HD substream header's parser still allocates 4 small vectors
  a frame.
- The residual part's lines go into the spectra a spectrum at a time, and the inverse MDCT's
  overlap-add runs over halves of its window instead of looking each sample's place up.

On the aarch64 desktop that is 50 million cycles a decode of the real track, from 277 million
(`time -l`, 40 decodes in one process).

## Method

The `pieria-dts` example `decode` against `ffmpeg -f dts -i FILE -f f32le -`, both writing to
`/dev/null`: the commands take turns, the first run of each is dropped, and the median wall time
of the rest is given with the median processor time in brackets and the largest peak memory.
"Main" is `fe38e3dd`. The x86-64 binaries are glibc builds (`speed-and-memory.md`).

- **aarch64 desktop**, ffmpeg 9.0.2: the real track (151 frames; not in the repository), the
  committed `lbr-*.dtshd` streams one by one, and the 15 of them joined into one file (437
  frames, 37.3 s). 21 runs, 11 for the single streams. Other programs ran beside it (load
  averages of 20 to 25), on a machine with more cores than that.
- **Low-power x86-64** (SSE4.2, no AVX), ffmpeg 9.1: the committed streams and their join only,
  11 runs, at a load average under 1.0 when it started.

Both builds gave the same bytes as main's on every file timed, on both machines. The 6,700
randomized streams of `lbr/tests/runs.rs` (91,600 frames, 40,168 complete) gave the same
samples and the same complete frames as main's.

## Results

| File | Main | This | ffmpeg | Peak: this / ffmpeg |
|---|---|---|---|---|
| aarch64, real track | 81.1 ms (79.7) | 17.7 ms (16.3) | 33.1 ms (36.8) | 3.4 / 14.9 MiB |
| aarch64, the streams joined | 211.1 ms (209.5) | 38.7 ms (37.3) | 40.8 ms (51.7) | 3.4 / 15.2 MiB |
| aarch64, `lbr-drift.dtshd` (91 frames) | 47.2 ms | 11.2 ms | 28.0 ms | 3.3 / 14.6 MiB |
| x86-64, the streams joined | 536.4 ms (530) | 116.6 ms (110) | 137.2 ms (140) | 4.9 / 53.5 MiB |
| x86-64, `lbr-drift.dtshd` | 116.6 ms (110) | 27.6 ms (20) | 94.7 ms (90) | 4.8 / 53.2 MiB |

Every committed stream decodes in less wall time than ffmpeg takes on both machines, and in
less memory: 3.7 to 11.2 ms against 23.9 to 28.0 ms on aarch64, 4.1 to 27.6 ms against 84.9 to
94.7 ms on x86-64.

## What is left

These files are short, and ffmpeg spends most of its time starting: 24 ms on aarch64 and 85 ms
on x86-64 for an 8-frame stream, where Pieria takes 4. A frame costs Pieria more. On the joined
streams Pieria takes about 80 µs a frame on aarch64 and 257 µs on x86-64, ffmpeg 38 µs and
119 µs; on the real track 93 µs against 60 µs on aarch64. So for streams longer than about 50 s
ffmpeg is faster in wall time on both machines, and a feature-length track takes Pieria two to
two and a half times as long.

The transform alone costs more than ffmpeg's whole frame: 64 DCT-IVs of 128 lines a frame, each
16,384 multiplications and additions, take 45 % of Pieria's time in a profile on aarch64 and
61 % on x86-64 (sampled before the sums went 32 at a time). A transform through a fast Fourier transform would take a small share of that, but it
rounds differently, so samples would no longer be main's to the bit. Splitting a frame's
transforms over threads would keep the samples. Both need a decision first.
