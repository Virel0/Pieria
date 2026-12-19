### Changed

- H.264 decoding on the processor runs fewer instructions again, with the same pictures: under
  `direct_8x8_inference_flag` the motion of a direct-predicted 8x8 block is worked out once
  where it was worked out for each of its four 4x4 blocks, the directional intra modes read
  their samples off one filtered line, the 4x4 inverse transform adds its residual to the
  prediction without leaving the registers, and a CAVLC block's levels are put in a loop of
  their own.
