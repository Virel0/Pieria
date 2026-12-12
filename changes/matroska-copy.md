### Added

- `pieria remux FILE OUT --format mkv [--streams N,N,...]` copies streams of a Matroska or MP4
  file into a Matroska file, as Melete's make-room compression copies the streams it doesn't
  encode, and prints what it copied as JSON.
- `pieria_remux::to_matroska` copies MP4 tracks into Matroska: codec records as codec private
  data, times on the movie's timeline with the edit list's priming as codec delay, languages,
  default flags, colour, HDR mastering metadata and light levels, rotation, Dolby Vision
  configuration and chapters.
- `pieria_mkv::copy_tracks` copies chosen tracks of a Matroska file.
- `pieria_mp4::matrices` reads each track's display matrix, and `Matrix::rotation` the quarter
  turns it makes.
- `pieria_mp4::Fragments::only` walks the fragments of chosen tracks alone, holding only their
  samples.

### Security

- A copy from an MP4 or AVI file refuses an index whose frames hold more bytes than the file, or
  outnumber its bytes, and the MP4 fragment walk refuses a fragment listing more samples than
  the file has bytes, so a small crafted file can't make a huge copy or take gigabytes of memory.
