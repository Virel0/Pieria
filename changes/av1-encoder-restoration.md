### Added

- `pieria-av1enc` can run loop restoration (`Tools::restoration`): the Wiener filter, the self
  guided filter or none for each unit, with Wiener coefficients and self guided projections
  estimated by least squares and each plane's type chosen by squared error and bits.
  `Tools::ALL` now turns on the deblocking filter, CDEF and loop restoration. Streams decode in
  dav1d to the encoder's own reconstruction, bit for bit, with each filter alone and all
  together.
