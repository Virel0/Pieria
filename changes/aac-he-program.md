### Added

- `pieria-aac` decodes HE-AAC and HE-AACv2 whose channels a program configuration of one
  single channel or one pair gives, in the config or in frames, to the samples ffmpeg gives.
  `pieria-audio` names a mono core's two channels the front pair, as for configuration 1.
  SBR under a program of more elements, or one that changes the channels, stays refused.
