Decision: Each job Pieria takes over from ffmpeg is timed, with its peak memory, against ffmpeg
on the same files, on low-power and on desktop-class hardware; where either uses threads, the
processor time is given beside the wall time (`threads.md`). The minimum to take a job over is
the same speed and the same peak memory; the aim is faster and less. There are no exceptions
below the minimum. Default limits are sized for the smallest devices it runs on. Decided
2026-12-10 (owner): one exception, MPEG-2 decoding on one thread, whose remaining gap to ffmpeg's
`-threads 1` is accepted (`release-profile.md`).
Decided 2026-12-19: on Linux the build timed is one linked against glibc, as the apps' images
run Pieria, not the static musl build: musl's allocator made the same AV1 encoder source take
2.2 to 2.4 times as long on four threads of an x86-64 machine
(`docs/benchmarks/2026-12-18-av1-kernels.md`), so musl timings judge the allocator, not Pieria.
Decided 2026-12-29: a second exception, for v0.1.0. Decoding 8-bit H.264 alone on a low-power
x86-64 machine may take 3 % longer than ffmpeg, as it does with 40 % of ffmpeg's memory
(`docs/benchmarks/2026-12-29-h264-cpu-kernels.md`). Several passes left no function that stands
out, so what is left would take restructuring. Closing it stays open for after the release
(#730), and no other job or machine is covered.

Why: Replacing ffmpeg is only worth it if nothing gets slower or heavier for the people using
the apps.

Date: 2026-12-05
