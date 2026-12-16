### Changed

- WavPack decodes faster, with the same samples: in stereo, up to five of a block's
  decorrelation passes run through it together, a frame at a time, instead of one pass and one
  channel at a time; the entropy coder reads a frame's two residuals in turn with each
  channel's state at hand, in hybrid and lossless blocks; a residual's logarithm is found
  without branches; the block checksum takes four samples a step; and a stereo block's
  channels are copied out in one pass. Hybrid lossy decoding takes 0.57 to 0.84 of main's
  time.
