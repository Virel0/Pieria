Decision: Once a `pieria transcode` that used NVDEC has written its output whole and closed it, the
command ends the process without closing NVIDIA's driver first.

- Everything else is closed and finished before: the encoder, the output files, the audio thread, the
  process that renames the file. Then the summary is printed, and the process ends with `_exit(2)`.
  Nothing that the driver's libraries set to run at a usual end does, as those would wait for its threads.
- Only the command does this, for a job that succeeded. Pieria's crates close what they open, as an
  app goes on after a job. A failed job closes the driver too, since another route may be tried.

Why: Closing it took 0.18 s of a job of 1.2 s, most of it spent waiting for one of the driver's threads,
which wakes every 0.25 s. The kernel takes back a process's memory, contexts and devices as it ends
anyway, as it does for one that is stopped, so closing them by hand first gains nothing.

Measured with driver 580, medians of three, the command's lock on (`docs/decisions/locked-in.md`): 30 s
of 1920x818 H.264 made 720 lines high takes 0.84 s, where it took 0.90 s before with neither, and
ffmpeg takes 0.94 s. The last segment after a seek takes 0.33 s, before 0.41 s, ffmpeg 0.44 s.

Date: 2026-12-30
