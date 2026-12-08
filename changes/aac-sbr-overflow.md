### Fixed

- HE-AAC: an SBR envelope level too large for ffmpeg (an "envelope scalefactor overflow") now
  takes the energy floor, as ffmpeg's output shows, instead of leaving its band empty; a
  coupled pair shares the floor out by its balance.
