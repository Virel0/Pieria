### Fixed

- `pieria_flac::read` steps over ID3v2 tags before a FLAC file's `fLaC` marker, which some
  taggers write, instead of refusing the file.
