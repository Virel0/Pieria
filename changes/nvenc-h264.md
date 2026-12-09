### Added

- H.264 encoding on NVIDIA GPUs through NVENC (`pieria-nvenc`): raw NV12 or planar 4:2:0
  pictures in fixed segments, each an IDR picture after the parameter sets then P pictures, at
  constant QP, CBR or VBR, with NVIDIA's presets and tunings and optional lookahead and adaptive
  quantisation; `pieria nvenc-encode` measures it.
