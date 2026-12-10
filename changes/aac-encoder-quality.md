### Changed

- `pieria-aac`'s AAC encoder spends its bits closer to where they lower the noise against the
  masks: its model's offsets are measured for AAC (14 dB below the masking energy for tones at
  every frequency, less for noise), the higher bands give way less when bits are short, and
  mid/side is taken a little more often. Average and constant bit
  rates now steer the decoder's buffer to 30% full, so they spend 99% or more of their bits
  rather than 97 to 99%, and a constant rate's stream ends on its bits to the byte.
