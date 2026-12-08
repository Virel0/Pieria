# Subnormals in parametric stereo's decorrelator, 2026-12-08

On the low-power x86-64 machine an HE-AACv2 stream that goes quiet decoded about five times
slower than a loud one, in Pieria and in ffmpeg alike. A profile of the decode example on a
stream of a 10-second tone and 290 seconds of silence (a release build with line tables, its
stacks sampled with gdb) put about 95 % of the time in parametric stereo's decorrelator: about
75 % in the all-pass links and 18 % in the transient gain.

A build that counted, at each stage, the values it stores and how many of them are subnormal
(not 0, below `f32::MIN_POSITIVE`) found them in two states only:

| Stream | All-pass links' values | Transient states | Anywhere else |
|---|---|---|---|
| Tone, then silence (HE-AACv2) | 26 % | 51 % | 0 |
| 5-minute tone (HE-AACv2) | 0 | 3.9 % | 0 |
| HE-AACv2 benchmark file | 0 | 1.0 % | 0 |
| HE-AAC stereo and mono benchmark files | none (no parametric stereo) | | 0 |
| Tone, then silence (HE-AAC, stereo and mono) | none (no parametric stereo) | | 0 |

"Anywhere else" is the core's output and overlap, SBR's analysis and synthesis banks and its
slots, the hybrid bands, the decorrelator's input history and the output samples. In silence the
two states fall towards 0 but settle on the smallest subnormals, where rounding keeps a product
with a factor above one half from falling further; this processor handles subnormals many times
slower than other values.

- **The transient states** (peak, excess and smoothed power of each band) store 0 in place of a
  subnormal as each is stored.
- **The links' states** are swept once per call, after the frame's slots. Flushing them at each
  store instead cost about 5 % on the loud HE-AACv2 files over flushing the transients alone,
  where the sweep costs about 2 %, and the sweep was the faster of the two on the quiet stream
  too (on `ac9d882`).

Flushing one alone on the quiet stream: the links took it from 7.39 to 2.48 s of processor time,
the transients to 6.45 s; both, to 1.16 s (on `ac9d882`).

## Method

As `2026-12-08-aac-tns.md`: its `he-stereo.aac`, `he-mono.aac` and HE-AACv2 file, and four
streams made for this from a 440 Hz tone at 44.1 kHz stereo: 5 minutes of it, and 10 seconds of
it followed by 290 seconds of digital silence, each as HE-AACv2 at 15 kbit/s and as HE-AAC at
48 kbit/s (AudioToolbox's encoder through ffmpeg). Each decoded by `pieria-aac`'s `decode` example to
`/dev/null`, against `ffmpeg -threads 1 -channel_order coded -i FILE -f f32le -`, each command
pinned to one core with `taskset`, the commands taking turns, 7 runs each: median wall time,
the median processor time in brackets. Main is `69f47ad`, built the same way as this change
(static `x86_64-unknown-linux-musl`, release, no `target-cpu`). On the low-power machine ffmpeg
ran through a link of another name, since a service there lowers the priority of processes named
`ffmpeg`. The AVX-512 machine's rows ran when its 1-minute load was under 1.0 with no other
ffmpeg running.

| Machine | Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|---|
| Low-power x86-64 | HE-AACv2, tone then silence | 7.36 s (7.32 s) | 1.10 s (1.09 s) | 7.81 s (7.79 s) | 0.94 → 0.14 |
| Low-power x86-64 | HE-AACv2, tone | 1.43 s (1.42 s) | 1.18 s (1.17 s) | 1.41 s (1.40 s) | 1.01 → 0.84 |
| Low-power x86-64 | HE-AACv2 | 1.40 s (1.39 s) | 1.28 s (1.28 s) | 1.33 s (1.33 s) | 1.05 → 0.96 |
| Low-power x86-64 | HE-AAC stereo | 954 ms (946 ms) | 950 ms (944 ms) | 1.40 s (1.39 s) | 0.68 → 0.68 |
| Low-power x86-64 | HE-AAC mono | 484 ms (480 ms) | 481 ms (478 ms) | 976 ms (968 ms) | 0.50 → 0.49 |
| Low-power x86-64 | HE-AAC, tone then silence | 748 ms (740 ms) | 746 ms (740 ms) | 1.21 s (1.20 s) | 0.62 → 0.61 |
| Low-power x86-64 | HE-AAC, tone | 923 ms (915 ms) | 919 ms (913 ms) | 1.24 s (1.23 s) | 0.74 → 0.74 |
| AVX-512 x86-64 | HE-AACv2, tone then silence | 284 ms (284 ms) | 279 ms (279 ms) | 202 ms (202 ms) | 1.41 → 1.38 |
| AVX-512 x86-64 | HE-AACv2, tone | 305 ms (305 ms) | 305 ms (305 ms) | 214 ms (214 ms) | 1.43 → 1.43 |
| AVX-512 x86-64 | HE-AACv2 | 331 ms (331 ms) | 332 ms (332 ms) | 235 ms (235 ms) | 1.41 → 1.41 |
| AVX-512 x86-64 | HE-AAC stereo | 266 ms (266 ms) | 261 ms (261 ms) | 231 ms (231 ms) | 1.15 → 1.13 |
| AVX-512 x86-64 | HE-AAC mono | 132 ms (131 ms) | 131 ms (131 ms) | 155 ms (155 ms) | 0.85 → 0.85 |
| AVX-512 x86-64 | HE-AAC, tone then silence | 205 ms (205 ms) | 200 ms (200 ms) | 182 ms (182 ms) | 1.13 → 1.10 |
| AVX-512 x86-64 | HE-AAC, tone | 248 ms (248 ms) | 246 ms (246 ms) | 196 ms (196 ms) | 1.27 → 1.26 |

The AVX-512 machine's processor handles subnormals at full speed, so the change does nothing
there; the HE-AAC rows have no parametric stereo and differ by noise. Peak memory is unchanged:
13.6 to 13.9 MiB on the low-power machine (ffmpeg 54 to 55 MiB), 12.4 MiB on the AVX-512 one
(ffmpeg 16 to 17 MiB).

## Same output

A build switching the flush on and off at run time, otherwise this change, decoded each input
both ways; with it off, its hashes equal main's on every input. Both ways gave the same bits:

| Inputs | Values compared | Values that differ |
|---|---|---|
| The AAC, SBR and PS fuzz corpora through the three targets' paths, 27,860 inputs | 8.42 billion | 0 |
| Every ADTS file in `pieria-aac`'s tests, 60 | all | 0 |
| The crafted parametric stereo streams of the mix, decorrelator, hybrid and decode tests | all | 0 |
| 48 HE-AAC and HE-AACv2 streams at 32, 44.1 and 48 kHz: noise and tones gated, faded or cut to silence | all | 0 |
| The four tone streams and the benchmark files | all | 0 |

The PS streams among the 48 store subnormals in the decorrelator hundreds of thousands of times
each, so the flush ran on them; the values it zeroes stay below anything that reaches the
output. Against ffmpeg nothing changes: the largest difference on the tone-then-silence HE-AACv2
stream is 7.7e-7 and its RMS difference 1.9e-8, on the HE-AACv2 benchmark file 5.5e-4 and
3.3e-6, before and after. Every existing test passes with its bounds unchanged.
