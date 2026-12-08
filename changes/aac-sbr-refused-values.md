### Fixed

- HE-AAC: after an SBR frame refused for a level or noise floor out of range, the next frames
  now step across time from what ffmpeg keeps of it: the values read up to the one refused, and
  the resolution of its last envelope.
