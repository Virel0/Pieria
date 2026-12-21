### Fixed

- `pieria remux --format mkv` keeps each tag's language elements and default flag as the source
  has them. It marked every tag as the default and added older language codes, so ffprobe could
  name another language's `SUMMARY` as the plain one in the copy.
