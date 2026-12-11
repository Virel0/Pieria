### Added

- `pieria-gpu`: compute shaders on pictures, GLSL compiled offline with glslang 16.7.0 and
  checked with SPIRV-Tools' validator, the SPIR-V committed (`crates/pieria-gpu/shaders/`).
  `Gpu::picture_processor` runs the first on NV12 or P010 pictures from the host: a change of
  bit depth (8 or 10) or range (narrow or full), at any size, and reports the GPU's time in the
  shader.
