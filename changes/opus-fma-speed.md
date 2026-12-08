### Changed

- Opus decoding takes 7 to 9 % less time on x86-64 processors with AVX2 and FMA, and 5 to 9 %
  less on arm64: CELT's synthesis and its spreading rotation fuse each multiplication with the
  addition it feeds there. The samples differ from before by rounding alone, at most 1.2e-7 of
  full scale on the test files, and are as close to ffmpeg's as before, give or take rounding
  in the last bit. Other processors give the same samples as before, bit for bit.
