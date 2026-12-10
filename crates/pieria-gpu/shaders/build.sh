#!/bin/sh
# Compiles the compute shaders to SPIR-V with Khronos' glslang and checks each with SPIRV-Tools'
# validator, writing the .spv files beside their sources, where the crate includes them. Run it
# after changing a shader and commit both; CI runs it with the same versions and fails if the
# committed files differ (docs/decisions/gpu-shaders.md).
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
    for out_bits in 8 10; do
        out=picture-$in_bits-$out_bits.spv
        "$GLSLANG" -V --target-env vulkan1.3 -g0 -O --quiet \
            -DIN_BITS=$in_bits -DOUT_BITS=$out_bits -o "$out" picture.comp
        "$SPIRV_VAL" --target-env vulkan1.3 "$out"
    done
done
