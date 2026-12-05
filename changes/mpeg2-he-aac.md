### Added

- `pieria-headers`: `mpeg2`, MPEG-2 video's sequence header and extensions, learned by
  observation. The probe reads its size, frame rate, pixel shape, profile, level, chroma, colour
  and interlacing in transport streams, Matroska and MP4.
- `pieria-headers`: `aac::sbr_at_end` and `aac::sbr_in_frames` tell from an AAC stream's frames
  whether it carries SBR (HE-AAC), for mono and stereo cores, as observed; `AacConfig::sbr` says
  whether the config signals it, and HE-AACv2's explicit form (object type 29) is read.

### Fixed

- `pieria-probe`: AAC whose config signals nothing about SBR, as Fraunhofer's implicit HE-AAC
  does, was reported as plain AAC at the core's rate; the frames now decide. A mono core with SBR
  and no PS signal no longer claims a profile or channel count, as it may carry HE-AACv2's
  stereo.
