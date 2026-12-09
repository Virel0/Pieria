### Changed

- HE-AAC and HE-AACv2 decode faster on one thread on x86-64 processors with AVX2, with the
  same samples: SBR's filter banks' modulation and parametric stereo's mixing are written out
  in AVX2 instructions, and parametric stereo's decorrelation and the AAC core's spectra and
  synthesis are compiled a second time for AVX2. Other processors run the code they ran
  before.
