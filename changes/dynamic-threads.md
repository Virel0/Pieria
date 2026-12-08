### Added

- `Threads::free`: as many threads as the machine has cores free when a job starts, for hosts
  that run batch jobs. On Linux an idle machine is seen at once from `/proc/loadavg`, and a busy
  one is measured from `/proc/stat` over 50 ms.

### Changed

- `pieria silence` and `convert` use every core the machine has free when `--threads` isn't
  given, and `loudness` up to 4 of them, instead of at most 4 threads. Where the system doesn't
  report processor time, they keep at most 4. `Threads::default` is unchanged.
- The ALAC encoder batches at most 32 frames however many threads it has, and threaded FLAC
  decoding hands its workers 32 KiB of frames at a time instead of 64 KiB, so more threads hold
  less memory.
