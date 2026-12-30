Decision: Before a host hands a job to Pieria instead of ffmpeg, the job is in `bench/compare.py`,
and its row there says how the two compare. The script runs each job a media server asks for
through both, on files `bench/compare_files.py` makes from one freely licensed film:

    python3 bench/compare_files.py --film FILM --out DIR
    python3 bench/compare.py --pieria target/release/pieria --files DIR --film FILM --results R
    python3 bench/compare.py --results R --table

- **The ffmpeg side** is the command the host runs, with its options, not the fastest ffmpeg could
  do. Both sides take their default thread counts.
- **The target** of every job is the speed rule's (`speed-and-memory.md`): no more wall time and
  no more peak memory than ffmpeg, and a right answer. The table calls a difference under 3 % level,
  as runs of one program differ by about that.
- **Right** is checked for each kind of job: facts, times and cues equal to ffmpeg's; lossless sound
  and decoded video bit for bit; a level within 0.1 LU of ffmpeg's `ebur128`; a transcode with as many
  pictures, at the same size, with an SSIM no more than 0.02 below ffmpeg's. Where the two are free
  to differ (AC-3's noise, a resampler's filter), the check says by how much they may.
- **Bits are matched:** both encoders are given a bit rate, and Pieria's is adjusted until both
  write the same number of bytes within 1 %, or a job could look fast by writing less.
- **A run counts** only if other programs left the machine alone, on Linux, where the system tells.
  ffmpeg is started under another name, as some systems give a program called `ffmpeg` less
  processor time.
- **What Pieria doesn't handle** stays in the table as "not handled", so it can't be forgotten.
- GPU rows compare the ways a host would use the same card: VA-API on both sides, or NVENC on both
  with NVDEC decoding, which Pieria picks by itself beside NVENC since 2026-12-30 (Vulkan Video before
  that), and CUDA for ffmpeg. The script runs a command of the user's after every GPU run and stops if
  it fails, to look for driver faults before going on.

Left out: hosts' image jobs (cropping artwork, picking colours), which Pieria doesn't do; VC-1,
as no free encoder makes a test file; and Dolby Vision, whose files aren't free.

Why: Parts were timed one by one as they were written, each with its own files and commands.
Nothing showed what a host would gain or lose by switching, and nothing noticed when a job had
no measurement at all.

Date: 2026-12-27

Update 2026-12-28

**Every night** `.github/workflows/compare.yml` runs the processor's jobs on main, on a film ffmpeg
makes there, so nothing is downloaded but Ubuntu's ffmpeg. `bench/compare_history.py` holds each
job's share of ffmpeg's time and memory against the median of the last seven runs. A job more than
a fifth above it, by at least 0.05 s or 8 MiB, or one that was right and no longer is, is measured
once more, and fails the run if it's so again. It's a notice, not a gate: no pull request waits for
it. Shares are compared because hosted machines differ from night to night and both programs take
turns on the same one. A slowdown that stays becomes the usual share after four nights, so a failed
run has to be looked at. The ratios themselves come from other hardware and a synthetic film, so
the targets are still judged on real films and the machines of the notes in `docs/benchmarks/`.

Decided 2026-12-30

**`--tuned` tries ffmpeg with faster options too,** in a table of its own: faster presets, a quicker
scaler, a plain loudness meter, a card's fastest level (`bench/compare_tuned.py`). Each variant is
given the bits of the host's command, and is called as good as Pieria only where its answer is right
and its pictures lose no more than 0.0005 of SSIM and 0.25 of VMAF against Pieria's. It says what a
host could have by tuning, and where Pieria has room left. The target stays the host's own
command: a job isn't slower for a user because of options nobody runs.

**`--vmaf` scores pictures by VMAF beside SSIM,** as SSIM alone hid a loss of the H.265 encoder
(`hevc-cpu-encoder.md`). It's an option because it takes longer than the jobs do.

**The VA-API commands are the host's again:** a variable rate, key pictures 600 apart, and pictures
the chip can't decode handed to it. They had left the rate control to the driver.
