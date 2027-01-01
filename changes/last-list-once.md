### Changed

- `pieria remux` and `pieria transcode` write the last segment's list once instead of twice in a
  row, which ends a job about 10 ms sooner on ext4.
