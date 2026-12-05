### Added

- `pieria-headers`: AAC configs with channel configuration 0 give their channel count from the
  program configuration that follows, and HE-AAC's explicit form (object type 5 first) reads as
  AAC LC with SBR. Channel configurations 7 (8 channels) and 11 (7 channels), from Apple's
  encoder, are known too. All three were learned by observation, as the rest of AAC's setup
  data was.
