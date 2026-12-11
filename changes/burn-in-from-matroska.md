### Added

- `pieria gpu-decode --subtitles FILE --subtitle-stream N`: FILE may be a Matroska or WebM file,
  whose subtitle stream N (by its place in `pieria probe`'s streams; the first subtitle stream
  by default) is burned in. Text tracks (ASS, SSA, SubRip, WebVTT) are drawn as a file of
  them is, with the fonts attached to the file offered after those of `--fonts`. Picture
  tracks (PGS, DVB, VobSub) are decoded as their times come, their frame scaled to fit the
  output with its shape kept, centred and on the bottom edge, and coded as the video is. Times
  count from the video track's first picture put out, as the decoded stream's do;
  `--video-stream N` names the video stream where a file has several. The summary counts
  subtitle pictures left out as too large (`subtitle_pictures_skipped`) and times held
  (`subtitle_times_held`).
- `pieria-headers`: `hevc::Skipping`, which pictures a decoder skips where a sequence starts.
- `pieria-subs`: `Picture::fitted` lays a picture subtitle on video of another size, and
  `durations` times Matroska blocks without a BlockDuration as RFC 9559 says, and
  `reads_matroska` says which text codecs `from_matroska` reads.

### Changed

- `pieria subtitles`: a Matroska text block without a BlockDuration lasts the track's
  DefaultDuration, else until the next block that starts later, else to the segment's end,
  rather than no time at all; picture packets without one take the track's DefaultDuration.
