Decision: Each job Pieria takes over from ffmpeg is timed, with its peak memory, against ffmpeg
on the same files, on low-power and on desktop-class hardware; where either uses threads, the
processor time is given beside the wall time (`threads.md`). The minimum to take a job over is
the same speed and the same peak memory; the aim is faster and less. There are no exceptions
below the minimum. Default limits are sized for the smallest devices it runs on. Decided
2026-12-10 (owner): one exception, MPEG-2 decoding on one thread, whose remaining gap to ffmpeg's
`-threads 1` is accepted (`release-profile.md`).

Why: Replacing ffmpeg is only worth it if nothing gets slower or heavier for the people using
the apps.

Date: 2026-12-05
