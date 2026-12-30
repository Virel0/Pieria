### Fixed

- `pieria-headers`: an H.264 stream that starts at a picture that isn't IDR, as after a seek into
  an open GOP, no longer loses pictures up to the next keyframe where its marking or reference
  lists name pictures from before the start.
