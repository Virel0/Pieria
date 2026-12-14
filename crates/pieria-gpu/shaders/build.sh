#!/bin/sh
# Compiles the compute shaders to SPIR-V with Khronos' glslang and checks each with SPIRV-Tools'
# validator, writing the .spv files beside their sources, where the crate includes them. Run it
# after changing a shader and commit both. It is also the check that the committed files match
# their sources: run it with the pinned versions, and `git status` must then show no change to
# them (docs/decisions/gpu-shaders.md). CI does the same on every change to the shaders
# (.github/workflows/shaders.yml).
#
#   GLSLANG=/path/to/glslang SPIRV_VAL=/path/to/spirv-val ./build.sh
set -eu
cd "$(dirname "$0")"
GLSLANG=${GLSLANG:-glslang}
SPIRV_VAL=${SPIRV_VAL:-spirv-val}

# Other versions may compile to other bytes, so CI's comparison would fail; refuse them here.
"$GLSLANG" --version | grep -q '^Glslang Version: 11:16\.7\.0$' ||
    { echo "build.sh: needs glslang 16.7.0" >&2; exit 1; }
"$SPIRV_VAL" --version | grep -q '^SPIRV-Tools v2026\.5 ' ||
    { echo "build.sh: needs spirv-val from SPIRV-Tools v2026.5" >&2; exit 1; }

for in_bits in 8 10; do
    out=across-$in_bits.spv
    "$GLSLANG" -V --target-env vulkan1.3 -g0 -O --quiet -DIN_BITS=$in_bits -o "$out" across.comp
    "$SPIRV_VAL" --target-env vulkan1.3 "$out"
    for out_bits in 8 10; do
        out=picture-$in_bits-$out_bits.spv
        "$GLSLANG" -V --target-env vulkan1.3 -g0 -O --quiet \
            -DIN_BITS=$in_bits -DOUT_BITS=$out_bits -o "$out" picture.comp
        "$SPIRV_VAL" --target-env vulkan1.3 "$out"
    done
done

for out_bits in 8 10; do
    out=composite-$out_bits.spv
    "$GLSLANG" -V --target-env vulkan1.3 -g0 -O --quiet -DOUT_BITS=$out_bits -o "$out" \
        composite.comp
    "$SPIRV_VAL" --target-env vulkan1.3 "$out"
done

# Dolby Vision profile 5's pass (dolby-vision-5 feature): composing, converting, then the steep
# conversions converting left.
for stage in 0 1 2; do
    out=dovi5-$stage.spv
    "$GLSLANG" -V --target-env vulkan1.3 -g0 -O --quiet -DSTAGE=$stage -o "$out" dovi5.comp
    "$SPIRV_VAL" --target-env vulkan1.3 "$out"
done
