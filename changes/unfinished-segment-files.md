### Fixed

- `pieria transcode` removes a segment's temporary file (`segN.ts.part`) where writing its last bytes
  or renaming it fails, as it did where an earlier write failed.
