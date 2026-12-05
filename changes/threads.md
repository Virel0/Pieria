### Added

- `pieria_core::Threads`, how many threads a job may use (by default what the processor offers,
  at most 4), and `pieria_core::pipeline`, which runs a job's reading on a thread of its own
  (`read_ahead`) or its work on several in order (`ordered`), with the same output as one
  thread. `Error::Thread` says a thread couldn't be started or stopped early; the command
  exits with status 4 for it, so the host hands the job to another tool.
- `pieria remux --threads N`. With more than one, the default on a processor with several
  cores, the frames are read on a thread of their own while the segments are written: 28 to
  44 % less wall time on a low-power x86-64 machine, with the same segments.
