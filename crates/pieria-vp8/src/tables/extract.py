"""Copies the long tables of RFC 6386 out of its own text and writes them as Rust beside this
script, then runs rustfmt on them.

    python3 extract.py RFC_TEXT

RFC_TEXT is the plain text the RFC Editor publishes. Each table is found by the line that defines
it, in sections 1 to 19, and every number in its braces is taken in order, past the page breaks and
comments between them. Its shape, read from the nesting of the braces, must be the one listed here
beside its name, so a table that was misread stops the script instead of coming out wrong. Standard
library only.
"""

import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = "Source: RFC 6386, VP8 Data Format and Decoding Guide (November 2011)."

# File, then its heading, then (name in the text, name here, type, shape, what it is).
FILES = [
    (
        "coefs",
        "The probabilities of coefficient tokens (section 13).",
        [
            (
                "coeff_update_probs",
                "COEF_UPDATE_PROBS",
                "u8",
                [4, 8, 3, 11],
                "How likely each probability of a token is kept (13.4).",
            ),
            (
                "default_coeff_probs",
                "DEFAULT_COEF_PROBS",
                "u8",
                [4, 8, 3, 11],
                "The probabilities of tokens a key frame starts from (13.5).",
            ),
        ],
    ),
    (
        "modes",
        "The probabilities of a key frame's subblock modes (11.5), and the quantizer steps (14.1).",
        [
            (
                "kf_bmode_prob",
                "KEY_SUBMODE_PROBS",
                "u8",
                [10, 10, 9],
                "By the modes of the subblocks above and to the left.",
            ),
            ("dc_qlookup", "DC_STEPS", "i16", [128], "The steps of first coefficients."),
            ("ac_qlookup", "AC_STEPS", "i16", [128], "The steps of the other coefficients."),
        ],
    ),
]


def body(text, name):
    """The braces that follow the definition of `name`."""
    found = re.search(r"\b" + name + r"\s*(\[[^\]]*\]\s*)+=\s*\{", text)
    if not found:
        sys.exit(f"{name}: not found")
    start = found.end() - 1
    depth = 0
    for at in range(start, len(text)):
        depth += {"{": 1, "}": -1}.get(text[at], 0)
        if depth == 0:
            return text[start : at + 1]
    sys.exit(f"{name}: never closed")


def shape(value):
    """The lengths of nested lists, each level all of one length."""
    if not isinstance(value, list):
        return []
    inner = [shape(v) for v in value]
    if any(i != inner[0] for i in inner):
        sys.exit("a table with rows of several lengths")
    return [len(value)] + inner[0]


def main():
    text = open(sys.argv[1], encoding="ascii", errors="replace").read()
    text = text[: text.index("\n20.  Attachment One")]
    text = re.sub(r"(?m)^(Bankoski, et al\..*|RFC 6386 .*|\f)$", "", text)
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    for file, heading, tables in FILES:
        out = [f"//! {heading}\n//!\n//! {SOURCE}\n//! Written by `extract.py`.\n"]
        for name, ours, kind, wanted, what in tables:
            rust = re.sub(r"\s+", " ", body(text, name)).replace("{", "[").replace("}", "]")
            value = eval(rust, {"__builtins__": {}})  # Numbers, commas and brackets alone.
            if shape(value) != wanted:
                sys.exit(f"{name}: {shape(value)}, not {wanted}")
            of = kind
            for n in reversed(wanted):
                of = f"[{of}; {n}]"
            out.append(f"/// {what}\npub(crate) static {ours}: {of} = {value};\n")
        path = os.path.join(HERE, file + ".rs")
        with open(path, "w", encoding="ascii") as f:
            f.write("\n".join(out))
        subprocess.run(["rustfmt", "--edition", "2024", path], check=True)


main()
