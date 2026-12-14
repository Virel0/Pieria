"""Copies the tables the encoder needs out of the AV1 specification's own text and writes them
as Rust beside this script (`../cdf/defaults.rs`, `../cdf/inter.rs`, `../cdf/coeff0.rs` to
`coeff3.rs`, `scans.rs`, `quant.rs` and `spec.rs`), then runs rustfmt on them.

    python3 extract.py SPEC_DIR

SPEC_DIR holds the Markdown sources of the AV1 Bitstream & Decoding Process Specification, as
the Alliance for Open Media publishes them (the av1-spec repository at commit 5e04f3f, version
1.0.0 with errata 1: 06.bitstream.syntax.md, 08.decoding.process.md, 09.parsing.process.md,
10.additional.tables.md). Each table is found by its name, every number
in its braces is taken in order, and the count must equal the product of the dimensions given
here, so a table that moved or changed shape stops the script instead of coming out wrong.
Standard library only.
"""

import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
# Where the numbers come from, noted in every file written (docs/decisions/av1-encoder.md).
SOURCE = "Source: AOMediaCodec/av1-spec, commit 5e04f3f, (c) 2018 The Alliance for Open Media."
SRC = os.path.dirname(HERE)

# (Rust name, spec name, spec file, Rust type, dimensions).
CDFS = [
    ("INTRA_FRAME_Y_MODE", "Default_Intra_Frame_Y_Mode_Cdf", [5, 5, 14]),
    ("UV_MODE_CFL_ALLOWED", "Default_Uv_Mode_Cfl_Allowed_Cdf", [13, 15]),
    ("ANGLE_DELTA", "Default_Angle_Delta_Cdf", [8, 8]),
    ("PARTITION_W8", "Default_Partition_W8_Cdf", [4, 5]),
    ("PARTITION_W16", "Default_Partition_W16_Cdf", [4, 11]),
    ("PARTITION_W32", "Default_Partition_W32_Cdf", [4, 11]),
    ("PARTITION_W64", "Default_Partition_W64_Cdf", [4, 11]),
    ("SKIP", "Default_Skip_Cdf", [3, 3]),
    ("INTRA_TX_TYPE_SET1", "Default_Intra_Tx_Type_Set1_Cdf", [2, 13, 8]),
    ("INTRA_TX_TYPE_SET2", "Default_Intra_Tx_Type_Set2_Cdf", [3, 13, 6]),
    ("USE_WIENER", "Default_Use_Wiener_Cdf", [3]),
    ("USE_SGRPROJ", "Default_Use_Sgrproj_Cdf", [3]),
    ("RESTORATION_TYPE", "Default_Restoration_Type_Cdf", [4]),
]

# The CDFs inter frames add: intra modes outside key frames, the reference frame, the inter
# modes, the motion vector differences, and the inter transform types.
INTER_CDFS = [
    ("Y_MODE", "Default_Y_Mode_Cdf", [4, 14]),
    ("IS_INTER", "Default_Is_Inter_Cdf", [4, 3]),
    ("SINGLE_REF", "Default_Single_Ref_Cdf", [3, 6, 3]),
    ("NEW_MV", "Default_New_Mv_Cdf", [6, 3]),
    ("ZERO_MV", "Default_Zero_Mv_Cdf", [2, 3]),
    ("REF_MV", "Default_Ref_Mv_Cdf", [6, 3]),
    ("DRL_MODE", "Default_Drl_Mode_Cdf", [3, 3]),
    ("MV_JOINT", "Default_Mv_Joint_Cdf", [5]),
    ("MV_CLASS", "Default_Mv_Class_Cdf", [2, 12]),
    ("MV_CLASS0_BIT", "Default_Mv_Class0_Bit_Cdf", [3]),
    ("MV_CLASS0_FR", "Default_Mv_Class0_Fr_Cdf", [2, 2, 5]),
    ("MV_CLASS0_HP", "Default_Mv_Class0_Hp_Cdf", [3]),
    ("MV_SIGN", "Default_Mv_Sign_Cdf", [3]),
    ("MV_BIT", "Default_Mv_Bit_Cdf", [10, 3]),
    ("MV_FR", "Default_Mv_Fr_Cdf", [2, 5]),
    ("MV_HP", "Default_Mv_Hp_Cdf", [3]),
    ("INTER_TX_TYPE_SET1", "Default_Inter_Tx_Type_Set1_Cdf", [2, 17]),
    ("INTER_TX_TYPE_SET2", "Default_Inter_Tx_Type_Set2_Cdf", [13]),
    ("INTER_TX_TYPE_SET3", "Default_Inter_Tx_Type_Set3_Cdf", [4, 3]),
]

# The coefficient CDFs, each with the four quantizer contexts first. The square transforms
# coded here use only eob_pt_16, 64, 256 and 1024.
COEFF_CDFS = [
    ("txb_skip", "Default_Txb_Skip_Cdf", [5, 13, 3]),
    ("eob_pt_16", "Default_Eob_Pt_16_Cdf", [2, 2, 6]),
    ("eob_pt_64", "Default_Eob_Pt_64_Cdf", [2, 2, 8]),
    ("eob_pt_256", "Default_Eob_Pt_256_Cdf", [2, 2, 10]),
    ("eob_pt_1024", "Default_Eob_Pt_1024_Cdf", [2, 12]),
    ("eob_extra", "Default_Eob_Extra_Cdf", [5, 2, 9, 3]),
    ("dc_sign", "Default_Dc_Sign_Cdf", [2, 3, 3]),
    ("coeff_base_eob", "Default_Coeff_Base_Eob_Cdf", [5, 2, 4, 4]),
    ("coeff_base", "Default_Coeff_Base_Cdf", [5, 2, 42, 5]),
    ("coeff_br", "Default_Coeff_Br_Cdf", [5, 2, 21, 5]),
]

SCANS = [
    ("DEFAULT_SCAN_4X4", "Default_Scan_4x4", [16]),
    ("DEFAULT_SCAN_8X8", "Default_Scan_8x8", [64]),
    ("DEFAULT_SCAN_16X16", "Default_Scan_16x16", [256]),
    ("DEFAULT_SCAN_32X32", "Default_Scan_32x32", [1024]),
]

# Small tables: (Rust name, spec name, file, type, dimensions, how many leading entries to keep).
SMALL = [
    ("MODE_TO_ANGLE", "Mode_To_Angle", "10.additional.tables.md", "u16", [13]),
    ("DR_INTRA_DERIVATIVE", "Dr_Intra_Derivative", "10.additional.tables.md", "u16", [90]),
    ("SM_WEIGHTS_4", "Sm_Weights_Tx_4x4", "10.additional.tables.md", "u16", [4]),
    ("SM_WEIGHTS_8", "Sm_Weights_Tx_8x8", "10.additional.tables.md", "u16", [8]),
    ("SM_WEIGHTS_16", "Sm_Weights_Tx_16x16", "10.additional.tables.md", "u16", [16]),
    ("SM_WEIGHTS_32", "Sm_Weights_Tx_32x32", "10.additional.tables.md", "u16", [32]),
    ("COS128", "Cos128_Lookup", "08.decoding.process.md", "i32", [65]),
    ("INTRA_MODE_CONTEXT", "Intra_Mode_Context", "09.parsing.process.md", "u8", [13]),
    ("COEFF_BASE_CTX_OFFSET", "Coeff_Base_Ctx_Offset", "09.parsing.process.md", "u8", [19, 5, 5]),
    ("SIG_REF_DIFF_OFFSET", "Sig_Ref_Diff_Offset", "10.additional.tables.md", "u8", [3, 5, 2]),
    ("MAG_REF_OFFSET", "Mag_Ref_Offset_With_Tx_Class", "09.parsing.process.md", "u8", [3, 3, 2]),
    ("TRANSFORM_ROW_SHIFT", "Transform_Row_Shift", "08.decoding.process.md", "u8", [19]),
    ("SIZE_GROUP", "Size_Group", "10.additional.tables.md", "u8", [22]),
    ("SUBPEL_FILTERS", "Subpel_Filters", "08.decoding.process.md", "i16", [6, 16, 8]),
    ("CDEF_UV_DIR", "Cdef_Uv_Dir", "08.decoding.process.md", "u8", [2, 2, 8]),
    ("CDEF_DIV_TABLE", "Div_Table", "08.decoding.process.md", "i32", [9]),
    ("CDEF_PRI_TAPS", "Cdef_Pri_Taps", "08.decoding.process.md", "i32", [2, 2]),
    ("CDEF_SEC_TAPS", "Cdef_Sec_Taps", "08.decoding.process.md", "i32", [2, 2]),
    ("CDEF_DIRECTIONS", "Cdef_Directions", "08.decoding.process.md", "i8", [8, 2, 2]),
    ("SGR_PARAMS", "Sgr_Params", "08.decoding.process.md", "i32", [16, 4]),
    ("WIENER_TAPS_MIN", "Wiener_Taps_Min", "06.bitstream.syntax.md", "i32", [3]),
    ("WIENER_TAPS_MAX", "Wiener_Taps_Max", "06.bitstream.syntax.md", "i32", [3]),
    ("WIENER_TAPS_K", "Wiener_Taps_K", "06.bitstream.syntax.md", "u32", [3]),
    ("WIENER_TAPS_MID", "Wiener_Taps_Mid", "06.bitstream.syntax.md", "i32", [3]),
    ("SGRPROJ_XQD_MIN", "Sgrproj_Xqd_Min", "06.bitstream.syntax.md", "i32", [2]),
    ("SGRPROJ_XQD_MAX", "Sgrproj_Xqd_Max", "06.bitstream.syntax.md", "i32", [2]),
    ("SGRPROJ_XQD_MID", "Sgrproj_Xqd_Mid", "06.bitstream.syntax.md", "i32", [2]),
]


def table(spec, file, name, count):
    """The numbers of table `name` in `file`, which must number `count`."""
    text = open(os.path.join(spec, file), encoding="utf-8").read()
    match = re.search(r"^\s*" + re.escape(name) + r"\s*\[[^=]*=\s*\{", text, re.M)
    if not match:
        sys.exit(f"{name} not found in {file}")
    depth, i = 1, match.end()
    while depth:
        depth += {"{": 1, "}": -1}.get(text[i], 0)
        i += 1
    body = re.sub(r"//[^\n]*", "", text[match.end() : i - 1])
    numbers = []
    for item in re.split(r"[{},]", body):
        item = item.strip()
        if not item:
            continue
        # A few entries are written as products, such as `128 * 125`.
        if not re.fullmatch(r"-?\d+(\s*\*\s*-?\d+)*", item):
            sys.exit(f"{name}: can't read the entry {item!r}")
        value = 1
        for factor in item.split("*"):
            value *= int(factor)
        numbers.append(value)
    if len(numbers) != count:
        sys.exit(f"{name}: {len(numbers)} numbers, expected {count}")
    return numbers


def product(dims):
    n = 1
    for d in dims:
        n *= d
    return n


def array(numbers):
    return "[" + ", ".join(str(n) for n in numbers) + "]"


def dims_doc(spec_name, dims):
    shape = "".join(f"[{d}]" for d in dims)
    return f"/// `{spec_name}{shape}`" + (", flattened." if len(dims) > 1 else ".")


def header(what):
    return (
        f"//! {what}.\n//!\n"
        "//! Copied from the AV1 specification's text by `tables/extract.py`: run the script rather\n"
        "//! than edit this file by hand.\n//!\n"
        f"//! {SOURCE}\n\n"
    )


def write(path, text):
    with open(path, "w", encoding="utf-8") as out:
        out.write(text)
    subprocess.run(["rustfmt", "--edition", "2024", path], check=True)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    spec = sys.argv[1]
    tables = "10.additional.tables.md"

    text = header("The default CDFs of the syntax elements outside coefficients (10.3)")
    for rust, name, dims in CDFS:
        numbers = table(spec, tables, name, product(dims))
        text += f"{dims_doc(name, dims)}\npub(crate) const {rust}: [u16; {len(numbers)}] = {array(numbers)};\n\n"
    write(os.path.join(SRC, "cdf", "defaults.rs"), text)

    text = header("The default CDFs of the syntax elements inter frames add (10.3)")
    for rust, name, dims in INTER_CDFS:
        numbers = table(spec, tables, name, product(dims))
        text += f"{dims_doc(name, dims)}\npub(crate) const {rust}: [u16; {len(numbers)}] = {array(numbers)};\n\n"
    write(os.path.join(SRC, "cdf", "inter.rs"), text)

    per_q = {}
    for field, name, dims in COEFF_CDFS:
        size = product(dims)
        numbers = table(spec, tables, name, 4 * size)
        per_q[field] = [numbers[q * size : (q + 1) * size] for q in range(4)]
    for q in range(4):
        text = header(f"The default CDFs of the coefficients for quantizer context {q} (10.3)")
        text += "use super::CoeffDefaults;\n\n"
        text += f"/// The defaults `init_coeff_cdfs` copies for quantizer context {q}.\n"
        text += f"pub(crate) const COEFF_Q{q}: CoeffDefaults = CoeffDefaults {{\n"
        for field, _, _ in COEFF_CDFS:
            text += f"    {field}: {array(per_q[field][q])},\n"
        text += "};\n"
        write(os.path.join(SRC, "cdf", f"coeff{q}.rs"), text)

    text = header("The default scan orders of the square transforms (10.2)")
    for rust, name, dims in SCANS:
        numbers = table(spec, tables, name, product(dims))
        text += f"{dims_doc(name, dims)}\npub(crate) const {rust}: [u16; {len(numbers)}] = {array(numbers)};\n\n"
    write(os.path.join(HERE, "scans.rs"), text)

    text = header("The quantizer step lookups of 7.12.2, for 8 and 10 bits")
    for rust, name in [("DC_QLOOKUP", "Dc_Qlookup"), ("AC_QLOOKUP", "Ac_Qlookup")]:
        numbers = table(spec, "08.decoding.process.md", name, 3 * 256)[: 2 * 256]
        text += f"/// `{name}[0..2][256]`, flattened: 8 bits, then 10.\n"
        text += f"pub(crate) const {rust}: [u16; 512] = {array(numbers)};\n\n"
    write(os.path.join(HERE, "quant.rs"), text)

    text = header("Small lookup tables of sections 5.11, 7.11, 7.13, 7.15, 7.17, 8.3 and 10")
    for rust, name, file, kind, dims in SMALL:
        numbers = table(spec, file, name, product(dims))
        text += f"{dims_doc(name, dims)}\npub(crate) const {rust}: [{kind}; {len(numbers)}] = {array(numbers)};\n\n"
    write(os.path.join(HERE, "spec.rs"), text)


if __name__ == "__main__":
    main()
