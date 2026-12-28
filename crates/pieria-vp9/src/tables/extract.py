"""Copies the tables of the VP9 specification out of its own text and writes them as Rust beside
this script, then runs rustfmt on them.

    python3 extract.py SPEC_TEXT

SPEC_TEXT is the text of the VP9 Bitstream & Decoding Process Specification, version 0.7, as
`pdftotext -layout` gives it from the document the WebM project publishes. Each table is found
by its name, every entry in its braces is taken in order (the names of block sizes, transform
sizes and the like turned into their numbers), and its shape, read from the nesting of the
braces, must be the one listed here beside its name, so a table that moved, changed shape or was
misread stops the script instead of coming out wrong. Rows the specification writes short
(`cat_probs`) are filled with zeros. Standard library only.
"""

import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = (
    "Source: VP9 Bitstream & Decoding Process Specification, version 0.7 (22 February 2017),\n"
    "//! (c) Google, Inc., as the WebM project publishes it."
)

BLOCKS = "4X4 4X8 8X4 8X8 8X16 16X8 16X16 16X32 32X16 32X32 32X64 64X32 64X64".split()
NAMES = {"BLOCK_" + n: i for i, n in enumerate(BLOCKS)}
NAMES["BLOCK_INVALID"] = 14
NAMES.update({"TX_" + n: i for i, n in enumerate("4X4 8X8 16X16 32X32".split())})
NAMES.update({n: i for i, n in enumerate("DCT_DCT ADST_DCT DCT_ADST ADST_ADST".split())})
CONTEXTS = (
    "BOTH_ZERO ZERO_PLUS_PREDICTED BOTH_PREDICTED NEW_PLUS_NON_INTRA BOTH_NEW "
    "INTRA_PLUS_NON_INTRA BOTH_INTRA"
).split()
NAMES.update({n: i for i, n in enumerate(CONTEXTS)})
NAMES["INVALID_CASE"] = 9

# Tables written as one row of so many numbers, so that their files stay short.
FLAT = {"default_coef_probs": 1728}

# File, then its heading, then (name, type, shape) of each table in it.
FILES = [
    (
        "scans",
        "The scan orders of the coefficients (10.1).",
        [(f"{k}_scan_{n}x{n}", "u16", [n * n]) for n in (4, 8, 16) for k in ("default", "col", "row")]
        + [("default_scan_32x32", "u16", [1024])],
    ),
    (
        "sizes",
        "The conversion tables of block and transform sizes (10.2), and the small tables the\n"
        "//! syntax is given with (6.3 to 6.5).",
        [
            ("b_width_log2_lookup", "u8", [13]),
            ("b_height_log2_lookup", "u8", [13]),
            ("num_4x4_blocks_wide_lookup", "u8", [13]),
            ("num_4x4_blocks_high_lookup", "u8", [13]),
            ("mi_width_log2_lookup", "u8", [13]),
            ("num_8x8_blocks_wide_lookup", "u8", [13]),
            ("num_8x8_blocks_high_lookup", "u8", [13]),
            ("size_group_lookup", "u8", [13]),
            ("max_txsize_lookup", "u8", [13]),
            ("tx_mode_to_biggest_tx_size", "u8", [5]),
            ("subsize_lookup", "u8", [4, 13]),
            ("ss_size_lookup", "u8", [13, 2, 2]),
            ("coefband_4x4", "u8", [16]),
            ("coefband_8x8plus", "u8", [1024]),
            ("energy_class", "u8", [12]),
            ("mode2txfm_map", "u8", [14]),
            ("mv_ref_blocks", "i8", [13, 8, 2]),
            ("mode_2_counter", "u8", [14]),
            ("counter_to_context", "u8", [19]),
            ("idx_n_column_to_subblock", "u8", [4, 2]),
            ("extra_bits", "u8", [11, 3]),
            ("cat_probs", "u8", [7, 14]),
            ("inv_map_table", "u8", [255]),
        ],
    ),
    (
        "filters",
        "The interpolation filters (8.5.2.4) and the cosines of the inverse transforms (8.7.1.1).",
        [("subpel_filters", "i16", [4, 16, 8]), ("cos64_lookup", "i32", [33])],
    ),
    (
        "quant",
        "The quantizer steps (8.6.1), by bit depth: 8, 10 and 12.",
        [("dc_qlookup", "u16", [3, 256]), ("ac_qlookup", "u16", [3, 256])],
    ),
    (
        "coefs",
        "The Pareto table (10.3) and the default probabilities of the coefficients (10.5).",
        [("pareto_table", "u8", [128, 8]), ("default_coef_probs", "u8", [4, 2, 2, 6, 6, 3])],
    ),
    (
        "probs",
        "The fixed probabilities of intra frames (10.4) and the default probabilities of\n"
        "//! everything but the coefficients (10.5).",
        [
            ("kf_partition_probs", "u8", [16, 3]),
            ("kf_y_mode_probs", "u8", [10, 10, 9]),
            ("kf_uv_mode_probs", "u8", [10, 9]),
            ("default_partition_probs", "u8", [16, 3]),
            ("default_y_mode_probs", "u8", [4, 9]),
            ("default_uv_mode_probs", "u8", [10, 9]),
            ("default_skip_prob", "u8", [3]),
            ("default_is_inter_prob", "u8", [4]),
            ("default_comp_mode_prob", "u8", [5]),
            ("default_comp_ref_prob", "u8", [5]),
            ("default_single_ref_prob", "u8", [5, 2]),
            ("default_mv_sign_prob", "u8", [2]),
            ("default_mv_bits_prob", "u8", [2, 10]),
            ("default_mv_class0_bit_prob", "u8", [2]),
            ("default_tx_probs", "u8", [4, 2, 3]),
            ("default_inter_mode_probs", "u8", [7, 3]),
            ("default_interp_filter_probs", "u8", [4, 2]),
            ("default_mv_joint_probs", "u8", [3]),
            ("default_mv_class_probs", "u8", [2, 10]),
            ("default_mv_class0_fr_probs", "u8", [2, 2, 3]),
            ("default_mv_class0_hp_prob", "u8", [2]),
            ("default_mv_fr_probs", "u8", [2, 3]),
            ("default_mv_hp_prob", "u8", [2]),
        ],
    ),
]


def clean(text):
    """The text without page footers and comments."""
    lines = [
        line
        for line in text.splitlines()
        if "Copyright ©" not in line and "VP9 Bitstream & Decoding Process" not in line
    ]
    text = "\n".join(lines)
    text = re.sub(r"/\*.*?\*/", " ", text, flags=re.S)
    return re.sub(r"//[^\n]*", " ", text)


def parse(text, name):
    """The table `name` as nested lists."""
    found = re.search(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"\s*(\[[^\]=]*\]\s*)+=\s*\{", text)
    if not found:
        sys.exit(f"{name}: not found")
    at = found.end() - 1
    stack, top = [], None
    for token in re.finditer(r"[{}]|-?\d+|[A-Za-z_][A-Za-z0-9_]*", text[at:]):
        t = token.group()
        if t == "{":
            stack.append([])
        elif t == "}":
            top = stack.pop()
            if not stack:
                return top
            stack[-1].append(top)
        elif t in NAMES:
            stack[-1].append(NAMES[t])
        elif re.fullmatch(r"-?\d+", t):
            stack[-1].append(int(t))
        else:
            sys.exit(f"{name}: unknown name {t}")
    sys.exit(f"{name}: braces don't close")


def shaped(name, table, shape):
    """Checks `table` has `shape`, filling short rows of numbers with zeros."""
    if len(shape) == 1:
        if any(isinstance(x, list) for x in table) or len(table) > shape[0]:
            sys.exit(f"{name}: row of {len(table)}, not {shape[0]}")
        if len(table) < shape[0] and name != "cat_probs":
            sys.exit(f"{name}: row of {len(table)}, not {shape[0]}")
        return table + [0] * (shape[0] - len(table))
    if len(table) != shape[0]:
        sys.exit(f"{name}: {len(table)} rows, not {shape[0]}")
    return [shaped(name, row, shape[1:]) for row in table]


def flat(table):
    if isinstance(table, list):
        return [x for row in table for x in flat(row)]
    return [table]


def literal(table):
    if isinstance(table, list):
        return "[" + ",".join(literal(x) for x in table) + "]"
    return str(table)


def rust_type(kind, shape):
    for n in reversed(shape):
        kind = f"[{kind}; {n}]"
    return kind


def main():
    text = clean(open(sys.argv[1], encoding="utf-8").read())
    paths = []
    for file, heading, tables in FILES:
        out = [
            f"//! {heading}\n//!\n//! Copied from the VP9 specification's text by `extract.py`: "
            f"run the script rather\n//! than edit this file by hand.\n//!\n//! {SOURCE}\n"
        ]
        for name, kind, shape in tables:
            table = shaped(name, parse(text, name), shape)
            note = ""
            if name in FLAT:
                note = " as one row: `" + "".join(f"[{n}]" for n in shape) + "`"
                table, shape = flat(table), [FLAT[name]]
            out.append(
                f"/// `{name}`{note}.\npub(crate) const {name.upper()}: {rust_type(kind, shape)} = "
                f"{literal(table)};\n"
            )
        path = os.path.join(HERE, file + ".rs")
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(out))
        paths.append(path)
    subprocess.run(["rustfmt", "--edition", "2024", *paths], check=True)


if __name__ == "__main__":
    main()
