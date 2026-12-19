### Changed

- `pieria-dts`: DTS Express (LBR) decodes about four times as fast, with the same samples and
  the same complete frames: the tonal part's transform sums its 128 output lines side by side,
  each LPC code set's coefficients and drift are worked out once a frame with the drifts'
  recursions side by side, prefix codes are read through a table, residual levels through a
  table of amplitudes, and tones go straight into the spectra without a vector each frame.
