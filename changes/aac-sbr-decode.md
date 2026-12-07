### Added

- Decoding HE-AAC's SBR for one and two channels, with every frame class, coupled pairs and
  header changes, matching ffmpeg's output sample by sample in crafted streams. Inverse
  filtering is not decoded yet, and streams aren't yet recognised as HE-AAC on their own:
  `Decoder::new_sbr` takes a stream known to carry SBR.
