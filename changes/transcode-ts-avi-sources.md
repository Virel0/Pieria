### Added

- `pieria transcode` reads H.264 and H.265 from MPEG transport streams, M2TS among them, and from
  AVI, whose audio can only be copied. A run from a later segment of a transport stream finds its keyframe without reading what
  comes before it.
- `pieria-remux`'s `File::Ts`, `transport_start` and `transport_time`, and `Elementary::read`, which
  reads an AVI file's parameter sets.
