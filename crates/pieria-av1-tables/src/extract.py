"""Copies the tables of the AV1 specification out of its own text and writes them as Rust beside
this script, then runs rustfmt on them.

    python3 extract.py SPEC_TEXT

SPEC_TEXT is the text of the AV1 Bitstream & Decoding Process Specification, version 1.0.0 with
errata 1, as `pdftotext -layout` gives it from the document the Alliance for Open Media
publishes. Each table is found by its name, every entry in its braces is taken in order (the
names of block sizes, transform sizes and the like turned into their numbers, sums and products
worked out), and its shape, read from the nesting of the braces, must be the one listed here
beside its name, so a table that moved, changed shape or was misread stops the script instead
of coming out wrong. The quantizer matrices are written as the fundamental matrices the
others derive from (9.5.2), after checking that the derivation gives back every entry of the
specification's table. Standard library only.
"""

import os
import re
import subprocess
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = (
    "Source: AV1 Bitstream & Decoding Process Specification, version 1.0.0 with errata 1\n"
    "//! (AOMediaCodec/av1-spec, tag v1.0.0-errata1), (c) The Alliance for Open Media."
)


def names(prefix, items, start=0):
    return {prefix + n: i + start for i, n in enumerate(items)}


BLOCKS = (
    "4X4 4X8 8X4 8X8 8X16 16X8 16X16 16X32 32X16 32X32 32X64 64X32 64X64 64X128 128X64 "
    "128X128 4X16 16X4 8X32 32X8 16X64 64X16 INVALID"
).split()
TXS = (
    "4X4 8X8 16X16 32X32 64X64 4X8 8X4 8X16 16X8 16X32 32X16 32X64 64X32 4X16 16X4 8X32 32X8 "
    "16X64 64X16"
).split()
TX_TYPES = (
    "DCT_DCT ADST_DCT DCT_ADST ADST_ADST FLIPADST_DCT DCT_FLIPADST FLIPADST_FLIPADST "
    "ADST_FLIPADST FLIPADST_ADST IDTX V_DCT H_DCT V_ADST H_ADST V_FLIPADST H_FLIPADST"
).split()
MODES = (
    "DC_PRED V_PRED H_PRED D45_PRED D135_PRED D113_PRED D157_PRED D203_PRED D67_PRED "
    "SMOOTH_PRED SMOOTH_V_PRED SMOOTH_H_PRED PAETH_PRED UV_CFL_PRED"
).split()
WEDGES = "HORIZONTAL VERTICAL OBLIQUE27 OBLIQUE63 OBLIQUE117 OBLIQUE153".split()
REFS = "LAST_FRAME LAST2_FRAME LAST3_FRAME GOLDEN_FRAME BWDREF_FRAME ALTREF2_FRAME ALTREF_FRAME"
SYMBOLS = {
    **names("BLOCK_", BLOCKS),
    **names("TX_", TXS),
    **names("", TX_TYPES),
    **names("", MODES),
    **names("WEDGE_", WEDGES),
    **names("", REFS.split(), 1),
    **names("RESTORE_", "NONE WIENER SGRPROJ SWITCHABLE".split()),
    "MAX_LOOP_FILTER": 63,
    "MAX_FRAME_DISTANCE": 31,
    "SIG_COEF_CONTEXTS_2D": 26,
}

# The tables of each file written: (file, what its opening comment says, spec names).
FILES = [
    (
        "cdf_intra",
        "The default CDFs of the syntax elements every frame may hold (9.4)",
        """Intra_Frame_Y_Mode:5x5x14 Y_Mode:4x14 Uv_Mode_Cfl_Not_Allowed:13x14 Uv_Mode_Cfl_Allowed:13x15 Angle_Delta:8x8
        Partition_W8:4x5 Partition_W16:4x11 Partition_W32:4x11 Partition_W64:4x11 Partition_W128:4x9 Tx_8x8:3x3 Tx_16x16:3x4
        Tx_32x32:3x4 Tx_64x64:3x4 Txfm_Split:21x3 Filter_Intra:22x3 Filter_Intra_Mode:6 Segment_Id:3x9
        Segment_Id_Predicted:3x3 Skip:3x3 Intrabc:3 Delta_Q:5 Delta_Lf:5 Cfl_Sign:9 Cfl_Alpha:6x17 Use_Wiener:3
        Use_Sgrproj:3 Restoration_Type:4 Intra_Tx_Type_Set1:2x13x8 Intra_Tx_Type_Set2:3x13x6 Inter_Tx_Type_Set1:2x17
        Inter_Tx_Type_Set2:13 Inter_Tx_Type_Set3:4x3""",
    ),
    (
        "cdf_palette",
        "The default CDFs of the palette syntax elements (9.4)",
        """Palette_Y_Mode:7x3x3 Palette_Uv_Mode:2x3 Palette_Y_Size:7x8 Palette_Uv_Size:7x8
        Palette_Size_2_Y_Color:5x3 Palette_Size_3_Y_Color:5x4 Palette_Size_4_Y_Color:5x5
        Palette_Size_5_Y_Color:5x6 Palette_Size_6_Y_Color:5x7 Palette_Size_7_Y_Color:5x8
        Palette_Size_8_Y_Color:5x9 Palette_Size_2_Uv_Color:5x3 Palette_Size_3_Uv_Color:5x4
        Palette_Size_4_Uv_Color:5x5 Palette_Size_5_Uv_Color:5x6 Palette_Size_6_Uv_Color:5x7
        Palette_Size_7_Uv_Color:5x8 Palette_Size_8_Uv_Color:5x9""",
    ),
    (
        "cdf_inter",
        "The default CDFs of the syntax elements of inter frames (9.4)",
        """Is_Inter:4x3 Comp_Mode:5x3 Skip_Mode:3x3 Comp_Ref:3x3x3 Comp_Bwd_Ref:3x2x3 Single_Ref:3x6x3 Comp_Ref_Type:5x3
        Uni_Comp_Ref:3x3x3 Compound_Mode:8x9 New_Mv:6x3 Zero_Mv:2x3 Ref_Mv:6x3 Drl_Mode:3x3 Interp_Filter:16x4 Motion_Mode:22x4
        Use_Obmc:22x3 Compound_Idx:6x3 Comp_Group_Idx:6x3 Compound_Type:22x3 Inter_Intra:3x3 Inter_Intra_Mode:3x5
        Wedge_Index:22x17 Wedge_Inter_Intra:22x3 Mv_Joint:5 Mv_Class:2x12 Mv_Class0_Bit:3 Mv_Class0_Fr:2x2x5
        Mv_Class0_Hp:3 Mv_Sign:3 Mv_Bit:10x3 Mv_Fr:2x5 Mv_Hp:3""",
    ),
]
COEFF = """Txb_Skip Eob_Pt_16 Eob_Pt_32 Eob_Pt_64 Eob_Pt_128 Eob_Pt_256 Eob_Pt_512 Eob_Pt_1024
    Eob_Extra Dc_Sign Coeff_Base_Eob Coeff_Base Coeff_Br""".split()
SCANS = """4x4 4x8 8x4 8x8 8x16 16x8 16x16 4x16 16x4""".split()
DEFAULT_ONLY_SCANS = "16x32 32x16 32x32 8x32 32x8".split()
PLAIN = [
    (
        "sizes",
        "Block and transform sizes and what follows from them (9.3 and the syntax sections)",
        """Mi_Width_Log2:22 Mi_Height_Log2:22 Num_4x4_Blocks_Wide:22 Num_4x4_Blocks_High:22 Size_Group:22
        Max_Tx_Size_Rect:22 Max_Tx_Depth:22 Partition_Subsize:10x22 Subsampled_Size:22x2x2 Split_Tx_Size:19
        Tx_Size_Sqr:19 Tx_Size_Sqr_Up:19 Tx_Width:19 Tx_Height:19 Tx_Width_Log2:19 Tx_Height_Log2:19
        Adjusted_Tx_Size:19 Wedge_Bits:22 Mode_To_Txfm:14 Tx_Type_In_Set_Intra:3x16 Tx_Type_In_Set_Inter:4x16
        Tx_Type_Intra_Inv_Set1:7 Tx_Type_Intra_Inv_Set2:5 Tx_Type_Inter_Inv_Set1:16
        Tx_Type_Inter_Inv_Set2:12 Tx_Type_Inter_Inv_Set3:2 Segmentation_Feature_Bits:8
        Segmentation_Feature_Signed:8 Segmentation_Feature_Max:8 Remap_Lr_Type:4 Ref_Frame_List:5
        Transform_Row_Shift:19""",
    ),
    (
        "contexts",
        "The tables the choice of a CDF goes by (8.3.2, 9.3)",
        """Intra_Mode_Context:13 Compound_Mode_Ctx_Map:3x5 Coeff_Base_Ctx_Offset:19x5x5
        Coeff_Base_Pos_Ctx_Offset:3 Mag_Ref_Offset_With_Tx_Class:3x3x2 Sig_Ref_Diff_Offset:3x5x2
        Palette_Color_Context:9 Palette_Color_Hash_Multipliers:3""",
    ),
    (
        "predict",
        "The tables of intra and inter prediction (7.9 to 7.11, 9.3)",
        """Mode_To_Angle:13 Dr_Intra_Derivative:90 Sm_Weights_Tx_4x4:4 Sm_Weights_Tx_8x8:8
        Sm_Weights_Tx_16x16:16 Sm_Weights_Tx_32x32:32 Sm_Weights_Tx_64x64:64 Intra_Filter_Taps:5x8x7
        Filter_Intra_Mode_To_Intra_Dir:5 Intra_Edge_Kernel:3x5 Div_Mult:32 Subpel_Filters:6x16x8 Div_Lut:257
        Obmc_Mask_2:2 Obmc_Mask_4:4 Obmc_Mask_8:8 Obmc_Mask_16:16 Obmc_Mask_32:32
        Wedge_Master_Oblique_Odd:64 Wedge_Master_Oblique_Even:64 Wedge_Master_Vertical:64
        Wedge_Codebook:3x16x3 Ii_Weights_1d:128 Quant_Dist_Weight:4x2 Quant_Dist_Lookup:4x2""",
    ),
    ("warp", "The filters of warped motion (7.11.3.5)", "Warped_Filters:193x8"),
    (
        "quant",
        "Quantizer steps and the cosines of the inverse transforms (7.12.2, 7.13.2)",
        "Dc_Qlookup:3x256 Ac_Qlookup:3x256 Cos128_Lookup:65 Qm_Offset:19",
    ),
    (
        "filters",
        "The tables of CDEF, superres and loop restoration (7.15 to 7.17, 5.11.57, 5.11.58)",
        """Cdef_Uv_Dir:2x2x8 Div_Table:9 Cdef_Pri_Taps:2x2 Cdef_Sec_Taps:2x2 Cdef_Directions:8x2x2 Upscale_Filter:64x8
        Sgr_Params:16x4 Wiener_Taps_Min:3 Wiener_Taps_Max:3 Wiener_Taps_K:3 Wiener_Taps_Mid:3
        Sgrproj_Xqd_Min:2 Sgrproj_Xqd_Max:2 Sgrproj_Xqd_Mid:2""",
    ),
    ("grain", "The noise film grain is made from (7.18.3.3)", "Gaussian_Sequence:2048"),
]

TEXT = ""


def load(path):
    global TEXT
    lines = []
    for line in open(path, encoding="utf-8").read().split("\n"):
        if line.startswith("Section:") or "AV1 Bitstream & Decoding Process Spec" in line:
            continue
        lines.append(line)
    TEXT = re.sub(r"/\*.*?\*/", "", "\n".join(lines), flags=re.S)
    TEXT = re.sub(r"//[^\n]*", "", TEXT)


def parse(body):
    """The nested lists of a braced initializer. An entry may be a number, a name, or a sum
    or product of them."""
    # The text sets some negative entries with a space after their sign.
    body = re.sub(r"(?<=[,{])(\s*)-\s+(?=\d)", r"\1-", body)
    assert not re.search(r"-\s+\d", body), "a minus sign apart from its number"
    tokens = re.findall(r"[{},]|[^{},]+", body)
    stack = [[]]
    for tok in tokens:
        tok = tok.strip()
        if tok == "{":
            stack.append([])
        elif tok == "}":
            done = stack.pop()
            stack[-1].append(done)
        elif tok and tok != ",":
            # Entries a line break separates where the text leaves out a comma are taken apart.
            for part in re.findall(r"-?\w+(?:\s*[+*]\s*\w+)*", tok):
                expr = re.sub(r"[A-Za-z_][A-Za-z0-9_]*", lambda m: str(SYMBOLS[m[0]]), part)
                assert re.fullmatch(r"[-+* 0-9]+", expr), f"not a number: {part!r}"
                stack[-1].append(eval(expr))
    assert len(stack) == 1 and len(stack[0]) == 1, "unbalanced braces"
    return stack[0][0]


def shape(nested):
    if not isinstance(nested, list):
        return []
    inner = [shape(x) for x in nested]
    assert all(s == inner[0] for s in inner), f"ragged table: {inner[:4]}"
    return [len(nested)] + inner[0]


def flatten(nested):
    if not isinstance(nested, list):
        return [nested]
    return [v for x in nested for v in flatten(x)]


def table(name):
    """A table's nested lists, found by its name where it is defined."""
    found = re.search(r"\b" + name + r"\s*(\[[^\]=;{}]*\]\s*)+=\s*\{", TEXT)
    assert found, f"{name} not found"
    start = found.end() - 1
    depth = 0
    for at in range(start, len(TEXT)):
        if TEXT[at] == "{":
            depth += 1
        elif TEXT[at] == "}":
            depth -= 1
            if depth == 0:
                return parse(TEXT[start : at + 1])
    raise AssertionError(f"{name} never closes")


def rust_type(values):
    low, high = min(values), max(values)
    for name, a, b in [
        ("u8", 0, 255),
        ("i8", -128, 127),
        ("u16", 0, 65535),
        ("i16", -32768, 32767),
        ("i32", -(2**31), 2**31 - 1),
    ]:
        if a <= low and high <= b:
            return name
    raise AssertionError("values too wide")


def const(rust, values, doc, typ=None):
    typ = typ or rust_type(values)
    body = ", ".join(str(v) for v in values)
    return f"/// {doc}\npub const {rust}: [{typ}; {len(values)}] = [{body}];\n"


def dims(sh):
    return "".join(f"[{d}]" for d in sh)


def write(stem, about, items):
    path = os.path.join(HERE, stem + ".rs")
    head = (
        f"//! {about}.\n//!\n"
        "//! Copied from the AV1 specification's text by `extract.py`: run the script rather\n"
        f"//! than edit this file by hand.\n//!\n//! {SOURCE}\n\n"
    )
    with open(path, "w", encoding="utf-8") as out:
        out.write(head + "\n".join(items))
    subprocess.run(["rustfmt", "--edition", "2024", path], check=True)
    code = sum(1 for l in open(path) if l.strip() and not l.strip().startswith("//"))
    assert code <= 500, f"{stem}.rs has {code} lines of code: split it"


def cdf_files():
    for stem, about, listed in FILES:
        items = []
        for entry in listed.split():
            spec, expected = entry.split(":")
            full = f"Default_{spec}_Cdf"
            nested = table(full)
            sh = shape(nested)
            assert sh == [int(d) for d in expected.split("x")], f"{full} has shape {sh}"
            doc = f"`{full}`{dims(sh)}, its entries one after another."
            items.append(const(spec.upper(), flatten(nested), doc, "u16"))
        write(stem, about, items)


def coeff_files():
    tables = {spec: table(f"Default_{spec}_Cdf") for spec in COEFF}
    for q in range(4):
        fields = []
        for spec in COEFF:
            fields.append(f"{spec.lower()}: &{flatten(tables[spec][q])},")
        item = (
            f"/// The defaults `init_coeff_cdfs` copies for quantizer context {q}.\n"
            f"pub const COEFF_Q{q}: CoeffDefaults = CoeffDefaults {{ {' '.join(fields)} }};\n"
        )
        about = f"The default CDFs of the coefficients for quantizer context {q} (9.4)"
        write(f"cdf_coeff{q}", about, ["use super::CoeffDefaults;\n", item])
    return {spec: shape(tables[spec])[1:] for spec in COEFF}


def scan_file():
    items = []
    for size in SCANS + DEFAULT_ONLY_SCANS:
        kinds = ["Default"] if size in DEFAULT_ONLY_SCANS else ["Default", "Mrow", "Mcol"]
        for kind in kinds:
            full = f"{kind}_Scan_{size}"
            values = flatten(table(full))
            assert sorted(values) == list(range(len(values))), f"{full} is no permutation"
            items.append(const(full.upper(), values, f"`{full}`.", "u16"))
    write("scans", "The scan orders of the coefficients (9.2)", items)


def check_filters(spec, nested):
    """Interpolation filters' taps sum to one, 128: a lost sign shows here."""
    if spec in ("Warped_Filters", "Upscale_Filter"):
        assert all(sum(row) == 128 for row in nested), f"{spec}: taps don't sum to 128"
    if spec == "Subpel_Filters":
        assert all(sum(row) == 128 for kind in nested for row in kind), f"{spec}: taps"


def plain_files():
    for stem, about, listed in PLAIN:
        items = []
        for entry in listed.split():
            spec, expected = entry.split(":")
            nested = table(spec)
            sh = shape(nested)
            assert sh == [int(d) for d in expected.split("x")], f"{spec} has shape {sh}"
            check_filters(spec, nested)
            doc = f"`{spec}`{dims(sh)}" + (", its entries one after another." if len(sh) > 1 else ".")
            items.append(const(spec.upper(), flatten(nested), doc))
        write(stem, about, items)


TX_W = [4, 8, 16, 32, 64, 4, 8, 8, 16, 16, 32, 32, 64, 4, 16, 8, 32, 16, 64]
TX_H = [4, 8, 16, 32, 64, 8, 4, 16, 8, 32, 16, 64, 32, 16, 4, 32, 8, 64, 16]


def derive(square, wide, tall, tx):
    """9.5.2: the matrix of transform size `tx` from the fundamental ones."""
    w, h = min(TX_W[tx], 32), min(TX_H[tx], 32)
    if w == h:
        fund, fw, fh = square, 32, 32
    elif w > h:
        fund, fw, fh = wide, 32, 16
    else:
        fund, fw, fh = tall, 16, 32
    rw, rh = fw // w, fh // h
    pw, ph = (rw + 1) // 2 - 1, (rh + 1) // 2 - 1
    return [fund[(rh * i + ph) * fw + rw * j + pw] for i in range(h) for j in range(w)]


def qmatrix_files():
    offsets = flatten(table("Qm_Offset"))
    full = table("Quantizer_Matrix")
    assert shape(full) == [15, 2, 3344]
    triangles, wides = [], []
    for level in full:
        for plane in level:
            square = plane[offsets[3] : offsets[3] + 1024]
            tall = plane[offsets[9] : offsets[9] + 512]
            wide = plane[offsets[10] : offsets[10] + 512]
            for i in range(32):
                for j in range(32):
                    assert square[i * 32 + j] == square[j * 32 + i], "32x32 not symmetric"
            for i in range(32):
                for j in range(16):
                    assert tall[i * 16 + j] == wide[j * 32 + i], "16x32 is not 32x16 turned"
            for tx in range(19):
                got = derive(square, wide, tall, tx)
                at = offsets[tx]
                assert plane[at : at + len(got)] == got, f"derivation fails for size {tx}"
            triangles.append([square[i * 32 + j] for i in range(32) for j in range(i + 1)])
            wides.append(wide)
    everything = bytes(flatten(full))
    crc = zlib.crc32(everything)
    per = 6
    for part in range(30 // per):
        tri = [v for t in triangles[part * per : (part + 1) * per] for v in t]
        wid = [v for t in wides[part * per : (part + 1) * per] for v in t]
        first = part * per
        items = [
            const(
                f"QM_SQUARE_{part}",
                tri,
                f"The 32x32 matrices of sets {first} to {first + per - 1} (a set is a level's "
                "luma or chroma matrices, luma first), each as the 528 entries on and below "
                "its diagonal, a row after another: the matrices are symmetric.",
            ),
            const(
                f"QM_WIDE_{part}",
                wid,
                f"The 32x16 matrices (32 across) of sets {first} to {first + per - 1}, 512 "
                "entries each; a 16x32 matrix is its 32x16 one turned over its diagonal.",
            ),
        ]
        write(
            f"qmatrix{part}",
            "The fundamental quantizer matrices `Quantizer_Matrix` derives from (9.5), part "
            f"{part + 1} of {30 // per}",
            items,
        )
    return crc


def main():
    load(sys.argv[1])
    cdf_files()
    shapes = coeff_files()
    scan_file()
    plain_files()
    crc = qmatrix_files()
    print("coefficient shapes:", shapes)
    print(f"Quantizer_Matrix CRC-32: {crc:#010x}")


main()
