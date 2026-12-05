### Added

- `pieria-mp4`: `fragments` walks the samples in a fragmented file's movie fragments, with
  each sample's track, decode and presentation times, place, size, key frame flag and duration,
  numbered on from the movie atom's. `Movie::fragment_defaults` holds each track's defaults.
  The layouts were learned by observation; forms not observed are refused.
- `pieria-probe`: fragmented MP4 files get their duration, bit rate and frame rate, and the
  codecs that describe themselves only in their frames are read from their first fragment.
