### Changed

- Dolby Vision profile 5 on the GPU: conversions that need double-float arithmetic are queued
  and done by a dispatch of their own, so the few in a picture no longer hold up the rest. A
  synthetic 4K stream on a low-power GPU took 4.77 s for 60 pictures, against 5.09 s; output is
  unchanged.
