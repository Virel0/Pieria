### Changed

- `pieria-dts`: DTS Express (LBR) decoding runs the tonal part's DCT-IV through a 64-point FFT,
  four spectra at a time, instead of the sums of its definition, and draws noise eight values
  at a time. Samples change by rounding (at most 5.7e-6, and nearer ffmpeg's on 14 of the 16
  streams measured); the frames taken as complete are the same. A test now pins the decoder's
  output on the committed streams to its bits.
