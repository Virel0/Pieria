### Fixed

- HE-AACv2 streams that go quiet no longer decode several times slower from there on, on
  processors slow with subnormal floats: parametric stereo's decorrelator stores 0 in their
  place. The decoded samples are unchanged.
