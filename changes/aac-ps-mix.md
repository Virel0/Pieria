### Added

- Parametric stereo's two channels in `pieria_aac::ps::mix`: each band's mix of the mono and
  decorrelated signals by IID and ICC, turned by IPD and OPD, moving from envelope to envelope
  and across changes between the 20- and 34-band grids, measured from ffmpeg's decoder. Streams
  that carry parametric stereo are still refused.
