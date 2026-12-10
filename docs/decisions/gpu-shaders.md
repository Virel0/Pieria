Decision: Pieria's compute shaders are GLSL in `crates/pieria-gpu/shaders/`, compiled offline to
SPIR-V by Khronos' glslang and checked by SPIRV-Tools' validator (`spirv-val`), with the `.spv`
files committed beside their sources and built into the crate with `include_bytes!`. Nothing is
added to Pieria's build: no shader compiler, no build script, no new crate.

- **Tools, pinned:** `shaders/build.sh` compiles every shader and validates each result, and
  refuses any other versions than these, as another version may compile to other bytes:
  - glslang 16.7.0, the release binaries Khronos publishes on GitHub
    (`github.com/KhronosGroup/glslang/releases/tag/16.7.0`), checked against the SHA-256 sums
    GitHub lists beside them: `glslang-16.7.0-linux-x86_64-release.tar.gz`
    `d0b5b4e5c49555481787cbe609dc1852e5b3c2c077d2ff2c1c1286f2d8697b9c`. The release's
    binaries for other systems compile the shaders to the same bytes.
  - `spirv-val` from SPIRV-Tools v2026.5. SPIRV-Tools publishes its releases as source only, so
    `spirv-val` is built from the release's source
    (`github.com/KhronosGroup/SPIRV-Tools/archive/refs/tags/v2026.5.tar.gz`, SHA-256
    `ae39751afefb074ada047871beae5dce488d5f0c1c8144e778e0518db5fc8fca`) with SPIRV-Headers at
    the commit that release's `DEPS` names
    (`github.com/KhronosGroup/SPIRV-Headers/archive/fb1379425b16e58dcbdda7be0f8604a7f5cdce78.tar.gz`,
    SHA-256 `392a1bdee677e72186fa1bebca50231bc66a3c266ea3288a8aec5f2ff61e0074`). GitHub
    publishes no checksums for source archives; these are the archives' own, taken when they
    were first downloaded.
  - Flags: `-V --target-env vulkan1.3 -g0 -O`: SPIR-V 1.6 for Vulkan 1.3, which every device
    the decoders use already offers; no debug information, so no names or paths of the machine
    that built them; glslang's optimiser on. `spirv-val --target-env vulkan1.3` checks each.
- **One picture shader:** `picture.comp` turns a 4:2:0 picture into another, each invocation
  writing a 2x2 block of luma samples and the chroma pair beside it, in workgroups of 8x8. A
  storage image's format is fixed in the shader, so `build.sh` compiles it once for each input
  and output depth (`picture-8-8.spv` to `picture-10-10.spv`). What changes with the pictures
  is given at run time: the full or narrow range as specialization constants, fixed when the
  pipeline is made, and the sizes as push constants.
- **Scaling:** a picture may change size freely, down to an eighth of its width and height
  (`MAX_SHRINK`, so the filter's taps stay at most 33 along each axis). Sample positions are
  the centres of samples: output luma sample x sits at (x + 0.5) * in / out - 0.5 input
  samples. Each output sample is a weighted sum of the input samples strictly within the
  filter's reach, weights normalised to sum to one, and samples past an edge repeat the edge,
  so odd sizes and the last row and column need nothing special. Two filters:
  - bilinear, a triangle of radius 1;
  - bicubic, Catmull-Rom's cubic (Mitchell and Netravali's B = 0, C = 1/2), radius 2, the
    default: sharper than bilinear, it passes through the input samples (a picture kept at its
    size and siting comes out exactly as it went in), rings less than Lanczos' three lobes, and
    needs 16 taps a sample where Lanczos needs 36. It is the filter zimg (ffmpeg's `zscale`)
    calls bicubic with parameters 0 and 1/2, which the black-box comparisons use.

  When a picture shrinks, the filter is stretched by the ratio, so every input sample counts
  and nothing aliases; when it grows, it isn't.
- **Chroma siting:** each layout says where its chroma samples sit, as H.273's
  `chroma_sample_loc_type` does (0 to 5; type 0, beside the left luma sample and half a row
  down, where a stream doesn't say). Each output chroma sample is placed where its siting says
  among the output's luma samples, mapped into the input's luma samples, then into the input's
  chroma samples through the input's siting, and filtered there with the chroma planes' own
  stretch. So a change of siting alone resamples chroma, and luma is never touched by it.
- **Planes as images of their own:** the shader reads and writes four storage images, the
  input's luma and chroma planes and the output's, as 8-bit or 16-bit unsigned integers with
  one or two components (`R8_UINT`, `R8G8_UINT`, `R16_UINT`, `R16G16_UINT`). A picture is
  copied into the input planes, whether from a buffer the host filled or from a decoder's
  picture (each plane of NV12 and P010 copies to these formats), and the output planes are
  copied out. Devices must offer Vulkan 1.3, synchronization2,
  `shaderStorageImageExtendedFormats`, and those formats as storage images that copy both
  ways; others are passed over with the reason.
- **Code values:** samples are read as BT.709's and BT.2100's quantisation defines them, narrow
  range (luma 16 to 235 and chroma 16 to 240 around 128, times 2^(n-8)) or full range (0 to
  2^n - 1, chroma around 2^(n-1)), turned into E'Y, E'Cb and E'Cr, and written back as the
  nearest output code value, clamped to the code range only, so super-whites and footroom
  survive a change of depth. A 10-bit sample is the top ten bits of 16, as in P010. Narrow to
  narrow range at the same depth is exact, 8 to 10 bits multiplies by four, and 10 to 8 rounds
  to the nearest (4n + 2 rounds up).
- **Checked against the CPU:** `picture::reference` does the same maths in 64-bit floats, and
  the GPU tests (ignored in CI, run on a machine with a GPU through the shared GPU test thread)
  compare every sample of noise pictures, odd sizes included, on every device that runs the
  shader. The GPU computes in 32-bit floats, so a sample may differ by one code value where the
  exact result lies half way between two.
- **Shader time:** where the queue writes timestamps, the time between timestamps before and
  after the dispatch is added up and reported, as the GPU's time for the shader.

Why: The owner chose offline GLSL on 2026-12-10 over compiling at build time (naga as a
build-dependency lacks specialization constants and has weaker subgroup support in its SPIR-V)
and over compiling at run time or by hand. Committing the `.spv` keeps Pieria's build and
dependencies as they are, and recompiling with the same tools and comparing bytes keeps the
committed files honest: `shaders/build.sh` with the pinned versions, then `git status` showing
no change to them. For now that check is run by hand; a CI job that runs it on every change to
the shaders is proposed in a pull request of its own, as workflow changes need the owner's
approval. Copying each plane into an image of its own costs one copy on the GPU
per picture but needs nothing of the decoder's images beyond copying, which every driver
offers for them, where using a decoder's images as storage images would depend on each driver
listing storage use for its video formats. Integer formats let the shader read and write code
values exactly, with rounding under its own control.

Date: 2026-12-10
