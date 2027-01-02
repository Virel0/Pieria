### Changed

- `transcode --deinterlace marked` shares making a picture whole, and scaling it after that, between two
  threads on four processors or more. A 1080i job to 720 rows takes 4 % less time on a low-power
  x86-64 machine with four cores (`docs/benchmarks/2027-01-01-deinterlacing.md`). Files are the same.
