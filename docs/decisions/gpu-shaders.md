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
- **Colour:** three things the shader can do to colours (`picture::Colour`):
  - keep them: samples are only resampled and requantised;
  - change the matrix (SDR BT.601 to BT.709 or back, or to and from BT.2020): Y'CbCr to
    R'G'B' with one matrix's KR and KB and back with the other's. R'G'B' are left unclipped,
    and primaries and transfer are left alone, as for SDR the primaries of BT.601 and BT.709
    differ by less than the codes' own steps in most of the gamut;
  - tone-map HDR to SDR: BT.2100's PQ or HLG with BT.2020's primaries and matrix in, BT.709's
    primaries and matrix out, through the steps below.

  When colours change, each output luma sample is converted from luma and chroma both read at
  its own place, and each output chroma sample from chroma and from luma read at the chroma
  sample's place with the filter stretched to chroma's spacing, so the chroma put out carries
  no more detail than chroma can.
- **Tone mapping, step by step,** on R'G'B' clipped to 0 to 1:
  1. Display light: PQ's EOTF (SMPTE ST 2084 as BT.2100 table 4 gives it); for HLG, the
     inverse OETF and the reference OOTF of BT.2100 table 5 for a display of 1,000 cd/m2
     (system gamma 1.2, no black lift).
  2. BT.2390's EETF (Report ITU-R BT.2390-8, 5.4.1; later editions point elsewhere for it)
     from the mastering display's black and white to an SDR display of 0 to 203 cd/m2 by
     default, applied to the luminance (BT.2020's Y) with R, G and B scaled alike: the
     report's "YRGB" option, which keeps hue and saturation where tone mapping each of R', G'
     and B' would wash bright colours out towards white.
  3. Linear BT.2020 RGB to linear BT.709 RGB by the 3x3 matrix worked out from both sets of
     primaries and D65 (it matches BT.2087's to four places).
  4. Gamut mapping: a colour with a component past the display's white or below zero (bright
     saturated colours scaled with their luminance, and BT.2020 colours BT.709 can't show) is
     moved straight towards the grey of its luminance, as little as brings every component
     within 0 to 1. The luminance is taken from the BT.2020 light, which the change of
     primaries keeps and whose components are never negative; taken after it, the components
     of a dark colour far outside BT.709 cancel and 32-bit floats lose it. Luminance and hue are kept and saturation gives way, which
     clipping each component would not do.
  5. SDR signal: the inverse of BT.1886's EOTF with a black of 0 (a gamma of 1 / 2.4), as the
     result is display light, then BT.709's matrix.

  The mastering display's white is the stream's `MaxCLL` where it gives one from the SDR
  display's white up (no brighter than its mastering display), else the mastering display's
  peak, else 1,000 cd/m2; its black is the mastering display's minimum where that is at most
  5 cd/m2 (ST 2086's range, which H.265's D.3.28 keeps to) and below both whites, else 0. A
  `MaxCLL` below SDR white would say HDR content never gets brighter than SDR, which no HDR
  master means, and a black at or above the SDR display's white makes BT.2390's maxLum
  negative and every picture black, so both are taken as unsaid. BT.2390 allows
  10,000 cd/m2 where nothing is known, but most HDR10 content is mastered at 1,000 and treating
  it as 10,000 would darken all of it. HLG has no such metadata; its display is BT.2100's
  1,000 cd/m2 reference. The SDR display's white is 203 cd/m2 unless asked otherwise: BT.2408's
  HDR reference white, which BT.2408 maps SDR's full signal to when it converts between the
  two. BT.2390's EETF keeps everything below its knee (about 88 cd/m2 for a 1,000 cd/m2
  master) as it was, so those levels keep their brightness relative to that white, and HDR
  reference white itself comes out at about 159 cd/m2 (8-bit code 214). With a white of
  100 cd/m2 the knee falls to about 28 cd/m2 and everything below it is twice as bright
  relative to SDR's full signal.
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
- **In the decoders, frames stay on the GPU:** `set_process` on an H.264, H.265 or AV1 decoder,
  before its first picture, opens the session with its copy queue on a family that computes
  (rather than a copy-only one) and the picture shader's feature on. Each picture in output
  order is then copied from its slot (the decoded picture's two planes, cropped) into the
  pipeline's input planes, the shader runs, and the output planes are copied into a readback
  buffer, all in the one submission that copied pictures out before; the readback buffers are
  made large enough for the largest output. A pipeline is made when the first picture comes out
  and made again, once the GPU is idle, when a picture's size or depth or the processing asked
  for changes (an AV1 frame of another size, HDR metadata that arrives late). Processing can't
  be turned on or off once pictures are decoded, as the session's queues were chosen for it,
  nor changed to one whose pictures outgrow the readback buffers sized for the first: the
  decoder refuses such a change rather than reallocate under pictures in flight. Every check
  that can fail is made before a picture's command buffer is begun.
  Encoders take NV12 from the host for now, so the processed picture is read back once, as an
  unprocessed one was.
- **What the stream says, for the command line:** `pieria gpu-decode` reads the stream's
  transfer, matrix, range and chroma siting from its sequence parameter sets (VUI) or AV1
  sequence header, and its light from SEI messages (mastering display colour volume, payload
  137; content light level, 144) or AV1 metadata OBUs (`METADATA_TYPE_HDR_MDCV`,
  `METADATA_TYPE_HDR_CLL`) as the units go by (`pieria_headers::hdr`, fuzzed through the
  `headers` target). AV1 codes the mastering display's peak in 1/256 cd/m2, its black in
  1/16384 and its chromaticities in 0.16 fixed point; H.264 and H.265 code luminances in
  0.0001 cd/m2 and chromaticities in steps of 0.00002. All are kept in the latter's units. `--tonemap` on a
  stream whose transfer isn't PQ or HLG is refused with exit status 4. `--matrix` on a stream
  that doesn't name its matrix takes BT.601 for pictures up to 576 rows and BT.709 above, as SD
  and HD video are made. Tone-mapped pictures are put out narrow range with type 0 chroma
  siting, SDR's usual. Only Vulkan Video's decoders process pictures, so with any processing
  option `--api auto` decodes through Vulkan Video (VA-API isn't chosen and NVDEC doesn't take
  over, which would write pictures unprocessed), and `--api vaapi` or `nvdec` is refused.
- **Checked against the CPU:** `picture::reference` does the same maths in 64-bit floats, and
  the GPU tests (ignored in CI, run on a machine with a GPU through the shared GPU test thread)
  compare every sample of noise pictures, odd sizes included, on every device that runs the
  shader. The GPU computes in 32-bit floats, so a sample may differ by one code value where the
  exact result lies half way between two. Tone-mapped pictures may differ by more in up to
  about one sample in 37,000 (at most 7 code values seen at the default SDR white and 8 at
  100 cd/m2, on noise pictures): colours that gamut mapping
  leaves with a component at or near zero in linear light, where BT.1886's 1 / 2.4 power is
  infinitely steep, so a rounding error of 1e-5 there moves the encoded component by about two
  code values. The tests allow one sample in 10,000 to be off by up to 16.
- **Shader time:** where the queue writes timestamps, the time between timestamps before and
  after the dispatch is added up and reported, as the GPU's time for the shader.

Why: The owner chose offline GLSL on 2026-12-10 over compiling at build time (naga as a
build-dependency lacks specialization constants and has weaker subgroup support in its SPIR-V)
and over compiling at run time or by hand. Committing the `.spv` keeps Pieria's build and
dependencies as they are, and recompiling with the same tools and comparing bytes keeps the
committed files honest: `shaders/build.sh` with the pinned versions, then `git status` showing
no change to them. CI runs that check on every change to the shaders
(`.github/workflows/shaders.yml`). Copying each plane into an image of its own costs one copy on the GPU
per picture but needs nothing of the decoder's images beyond copying, which every driver
offers for them, where using a decoder's images as storage images would depend on each driver
listing storage use for its video formats. Integer formats let the shader read and write code
values exactly, with rounding under its own control.

Date: 2026-12-10
