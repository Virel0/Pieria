### Added

- Reading HE-AAC's SBR data in `pieria_aac::sbr::read`: headers, time grids of every class,
  envelopes, noise floors, coupled and uncoupled channel pairs, sinusoid flags, refusing what
  ffmpeg refuses and carrying the header's setup across frames as ffmpeg does; and the code book
  of a coupled pair's noise floor balances across time, measured from two AAC decoders.
