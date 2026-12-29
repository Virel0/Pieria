Decision: Decided 2026-12-10 (owner): release builds of the workspace use link-time optimization
across every crate (`lto = "fat"`) and one code generation unit per crate (`codegen-units = 1`),
set in the workspace's `[profile.release]`. Debug builds keep Cargo's defaults, and so did test
builds until 2026-12-29 (below).

With that, MPEG-2 decoding on one thread is accepted as it stands against ffmpeg's `-threads 1`,
though its wall time is still longer: 1.05 times ffmpeg's for 1080i on the desktop-class aarch64
machine and 1.49 times on the low-power x86-64 one
(`docs/benchmarks/2026-12-10-release-lto.md`). This is the one exception to `speed-and-memory.md`
so far, and it covers one thread only. Two ways to close the gap were measured and are not
taken:

- **Fused multiply-add in the inverse DCT,** about 10 % on aarch64 (`mpeg2-idct.md`). `simd.md`
  keeps fused multiply-add to Vorbis and Opus.
- **Writing the output on a thread of its own,** as ffmpeg does. `--threads 1` stays strictly one
  thread (`threads.md`).

Why: The hot loops of a job often span crates: a reader, a decoder, Pieria's core, the command
that writes the result. Inlining across them cut the time to decode the 1080i MPEG-2 stream on
one thread by 6 % on aarch64 and 4 % on x86-64, with the same output, bit for bit, and left
AAC and MP3 encoding and FLAC loudness within 1 % of where they were. A full release build takes
longer (12 s to 54 s on the aarch64 machine), which only release builds pay; CI builds no release
profile.
MP3 decoding wasn't timed then and lost 12 % on x86-64, mended since in the decoder
(`docs/benchmarks/2026-12-25-audio-decode-speed.md`).

Most of the gap that remains isn't decoding work. ffmpeg's `-threads 1` reads and writes on
other threads beside its decoder, so its processor time runs past its wall time: 15 % on aarch64
and 51 % on x86-64 for 1080i. In processor time Pieria's one thread uses less than ffmpeg's for
1080i on both machines (438 against 481 ms, 1,686 against 1,719 ms) and for 576i on aarch64; for
576i on x86-64 it uses 8 % more (929 against 862 ms). Fused multiply-add would take `simd.md`'s
exception past Vorbis and Opus, and an output thread would make `--threads 1` mean more than one
thread, both for a gap that comes mostly from ffmpeg's extra threads.

Date: 2026-12-10

Decided 2026-12-29: tests are built with light optimization (`opt-level = 1` in the workspace's
`[profile.test]`), because the encoders' tests had grown to most of a check run's time, and a run
on a slower machine passed the 45-minute limit. Without it, the tests of `pieria-av1enc`,
`pieria-hevcenc` and `pieria-h264enc` took 626 s on a 16-core aarch64 machine; with it, 43 s, and
building every test takes 120 s there instead of 31 s. Overflow checks and debug assertions stay
on, as the test profile has them whatever its optimization, so the tests check what they did.
