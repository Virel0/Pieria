Decision: `pieria-resample` changes decoded audio's sample rate through the `rubato` crate,
version 5.1.0, pinned: its synchronous FFT resampler (`Fft`) with its default Blackman-Harris
window, input and output blocks both fixed. A block holds an even number of the two rates'
smallest common block (each rate divided by their greatest common divisor), enough that its
shorter side, input or output, holds at least 1,024 samples. A `Resampler` takes Pieria's
planar blocks, integer or float, and hands out planar `f32` blocks at the new rate; a float
sample that isn't finite, or is 96 dB or more over full scale (2^16), is refused. It drops the
resampler's delay from the start and, once finished, has given ⌈input samples × new rate ÷ old
rate⌉ samples per channel, the count ffmpeg's `aresample` was observed to give (for inputs of
1,000 samples or more; for a few samples it gave none), so the output
starts and ends where the input did, in time to within 0.001 of a sample. Its memory is
bounded by `max_allocation`, as rates with little in common, such as 44,100 and 44,101 Hz,
need blocks of a second or more. The crate's asynchronous resamplers, for rates that drift,
aren't used.

`rubato` was vetted before use. Licence: MIT or Apache-2.0. It pulls in `audioadapter`,
`audioadapter-buffers`, `audioadapter-sample` and `realfft` (rubato's maintainer, MIT or
Apache-2.0, `realfft` MIT), `windowfunctions` (the same, MIT), `rustfft`, `primal-check`,
`strength_reduce` and `transpose` (MIT or Apache-2.0), `num-complex`, `num-integer` and
`num-traits` (MIT or Apache-2.0), `audio-codec-algorithms` (0BSD or Apache-2.0), and the
`visibility` macro (Zlib, MIT or Apache-2.0) with `syn`, `quote`, `proc-macro2` and
`unicode-ident`, which run at build time only. Upkeep: releases about monthly from 2025-12 to
5.1.0 on 2026-11-12; the latest issue was answered within two hours. No telemetry, and no
file, network, environment or process access in it or any of those; nothing prints outside
tests and doc comments. Build scripts: `num-traits` and the macro crates probe the compiler,
nothing more. `unsafe`: in `rubato` only in the asynchronous resamplers' interpolators (AVX,
SSE and NEON kernels, each checked for at run time, and unchecked indexing in the polynomial
ones), which Pieria doesn't use; its FFT resampler is safe Rust. Below it, `rustfft` has SIMD
kernels behind run-time CPU checks, `realfft` two blocks that view a buffer as complex
numbers, `transpose` unchecked indexing in its block transposes, and the `audioadapter`
buffers unchecked reads and writes after checking their sizes when made. It was fuzzed through
Pieria's resampler (the `resample` target) before use, which found one panic: a sample that
isn't a number makes its inverse FFT fail an `unwrap`, and sums of samples near `f32::MAX`
overflow into one, hence the bound on float samples.

Why: The plan names `rubato` for resampling, and it measured well. Sines from 5 % to 95 % of
the lower Nyquist frequency, from 44.1 to 48 kHz, 48 to 44.1, 96 and 192 to 48, 48 and 44.1 to
8, and 22.05 to 48, come out with no gain change (under 0.001 dB) and their error 134 to 141 dB
below them, the floor of `f32`. ffmpeg's default `aresample` loses 1 dB at 90 % and 4 dB at
95 % (0.4 and 2 dB going up from 44.1 kHz), and a tone just above the new Nyquist frequency
comes out of it 31 to 42 dB down, where `rubato`'s is 139 to 146 dB down. Even block counts matter: with an
odd one, the delay is half a sample off a whole number and every output lands half a sample
late or early. Blocks whose shorter side is shorter than 1,024 samples widened the transition
band (48 to 8 kHz lost 25 dB at 95 % with 172-sample output blocks); longer ones measured no
better and ran slower. The FFT resampler is the crate's fastest high-quality one for a fixed
ratio, which is all Melete needs: 48 kHz for levelled and Opus audio, 8 kHz for fingerprints.

The speed rule (`speed-and-memory.md`) holds resampling to ffmpeg's speed at matched quality,
not to its default. ffmpeg's default `aresample` is faster (0.18 s against 0.27 s for 44.1 to
48 kHz) because it filters less: it loses up to 4 dB below the new Nyquist frequency and lets
tones above it through 31 to 42 dB down. With `filter_size=128`, which comes closer to
`rubato`'s response, ffmpeg took 0.50 s against Pieria's 0.27 s. A job moves only if Pieria is
at least as fast as ffmpeg set to a quality no worse than Pieria's, and uses no more memory.

Date: 2026-12-05
