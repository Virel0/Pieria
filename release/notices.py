"""Write the notices of the libraries linked into Pieria, which `pieria licences` prints.

Run it after a change to Cargo.lock or the toolchain, with every crate already downloaded:

    python3 release/notices.py

It reads the licence files the crates came with, never the network. A test
(`crates/pieria-checks/tests/licence_notices.rs`) fails while the list is behind Cargo.lock.
"""
import json
from pathlib import Path
import re
import subprocess
import tomllib


ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/pieria-cli/src/licences"
# The licence taken where a crate offers several, the first it offers, and the file it is in.
TAKEN = (("MIT", "LICENSE-MIT"), ("Zlib", "LICENSE-ZLIB"), ("0BSD", "LICENSE-0BSD"),
         ("ISC", ""), ("BSD-2-Clause", ""), ("BSD-3-Clause", ""), ("Unicode-3.0", ""))
PLAIN = ("LICENSE", "LICENSE.txt")
# Files that say more than the licence taken does.
MORE = ("COPYRIGHT", "NOTICE", "LICENSE-UNICODE")
# What Rust's standard library links on the platforms Pieria builds for.
STANDARD = ("addr2line", "adler2", "gimli", "hashbrown", "libc", "miniz_oxide", "object",
            "rustc-demangle")
# The library's own sources, by its `COPYRIGHT-library.html`.
OWN = (("MIT", "Rust's standard library: Copyright (c) The Rust Project Developers "
        "(https://thanks.rust-lang.org), 2014 Alex Crichton, "
        "2019 The Crossbeam Project Developers"),
       ("Unicode-3.0", "Rust's standard library's tables: Copyright © 1991-2024 Unicode, Inc."))
# Headers whose declarations are translated into Pieria's sources, which open with their notices.
HEADERS = (("NVIDIA's nvEncodeAPI.h", "crates/pieria-nvenc/src/ffi.rs"),
           ("libva's headers", "crates/pieria-vaapi/src/ffi*"),
           ("the Khronos registry's Vulkan headers", "crates/pieria-gpu/src/vulkan/**/*.rs"))
# Decoders ported from their makers' own, whose licences are in the crates they went into.
PORTED = (("Monkey's Audio's decoder", "crates/pieria-ape/LICENSE-MONKEYS-AUDIO"),
          ("Musepack's decoder", "crates/pieria-mpc/LICENSE-MUSEPACK"))
RULE = "-" * 78


def cargo():
    """The registry crates linked into the CLI, and those Cargo.lock has for other uses."""
    said = subprocess.run(["cargo", "metadata", "--offline", "--locked", "--format-version", "1"],
                          cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout
    data = json.loads(said)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    linked, queue = set(), [i for i, p in packages.items() if p["name"] == "pieria-cli"]
    while queue:
        at = queue.pop()
        macro = any("proc-macro" in t["kind"] for t in packages[at]["targets"])
        if at in linked or macro:
            continue
        linked.add(at)
        queue += [d["pkg"] for d in nodes[at]["deps"]
                  if any(k["kind"] is None for k in d["dep_kinds"])]
    outside = sorted((p for p in packages.values() if p["source"]),
                     key=lambda p: (p["name"], p["version"]))
    return ([p for p in outside if p["id"] in linked],
            [p for p in outside if p["id"] not in linked])


def tidy(text):
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").expandtabs(4).split("\n")]
    return re.sub(r"\n{3,}", "\n\n", "\n".join(lines)).strip("\n")


def of_crate(folder, offered):
    """The licence taken of those `offered`, its text, and what else the crate's files say."""
    offered = set(re.split(r"\s+OR\s+|/", offered))
    licence, file = next((l, f) for l, f in TAKEN if l in offered)
    found = [folder / f for f in (file, *PLAIN) if f and (folder / f).is_file()]
    text = tidy(found[0].read_text(encoding="utf-8")) if found else None
    more = [tidy((folder / f).read_text(encoding="utf-8")) for f in MORE if (folder / f).is_file()]
    return licence, text, more


def standard(registry):
    """The crates the standard library links, in whichever version was downloaded last."""
    for name in STANDARD:
        folder = max(registry.glob(f"{name}-[0-9]*"))
        manifest = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))["package"]
        yield f"{name} (in Rust's standard library)", folder, manifest


def parted(text):
    """A licence's copyright lines and the rest, which many crates share word for word."""
    held = [line.strip() for line in text.split("\n")
            if re.match(r"\s*(Copyright |\(c\)|©)", line, re.I)
            and not re.search("holder|permission|copyright notice", line, re.I)]
    rest = "\n".join(line for line in text.split("\n") if line.strip() not in held)
    rest = re.sub(r"^\s*(The )?MIT License( \(MIT\))?\s*\n", "", rest)
    return held, tidy(rest)


def same(text):
    return re.sub(r"[\s\"'`“”*]+", " ", text).strip().lower()


def translated():
    """The headers' notices, from the comments the files translated from them open with."""
    for name, where in HEADERS:
        held, rest = [], ""
        for path in sorted(p for w in ROOT.glob(where) for p in (w.rglob("*.rs") if w.is_dir() else [w])):
            comment = re.match(r"(//( .*)?\n)*", path.read_text(encoding="utf-8")).group()
            text = re.sub(r"^// ?", "", comment, flags=re.M)
            if "Permission is hereby granted" in text:
                held += re.findall(r"Copyright (?:\(c\) )?\d[^\"\n]*", text)
                rest = text[text.index("Permission is hereby"):text.rindex("SOFTWARE.") + 9]
        yield f"{name}: {'; '.join(sorted(set(held)))}", tidy(rest)


def ported():
    """The notices of the ported decoders, each with the licence as its maker words it."""
    for name, file in PORTED:
        held, rest = parted(tidy((ROOT / file).read_text(encoding="utf-8")))
        yield f"{name}: {'; '.join(held)}", rest


def main():
    linked, left = cargo()
    folders = [(f"{p['name']} {p['version']}", Path(p["manifest_path"]).parent, p) for p in linked]
    folders += standard(folders[0][1].parent)
    groups, extra = {}, {}
    for name, folder, package in folders:
        licence, text, more = of_crate(folder, package["license"])
        held, rest = parted(text) if text else ([], None)
        if not held and package["authors"]:
            held = ["by " + ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in package["authors"])]
        # Texts are compared without line breaks and quotes, which differ from crate to crate.
        key = (licence, same(rest) if rest else None)
        groups.setdefault(key, [rest, []])[1].append(f"{name}: {'; '.join(held) or 'no name given'}")
        for note in more:
            extra.setdefault(note, []).append(name)
    for notice, rest in translated():
        groups.setdefault(("MIT", same(rest)), [rest, []])[1].append(notice)
    for notice, rest in ported():
        groups.setdefault(("BSD-3-Clause", same(rest)), [rest, []])[1].append(notice)
    # What came without its licence's text goes with the text most others came with.
    bare = [(k[0], c) for k in groups if k[1] is None for c in groups[k][1]]
    groups = {k: g for k, g in groups.items() if k[1]}
    for licence, notice in (*bare, *OWN):
        most = max((k for k in groups if k[0] == licence), key=lambda k: len(groups[k][1]))
        groups[most][1].append(notice)
    parts = ["The libraries, headers and decoders below are built in too, each under the licence it is "
             "listed with."]
    for (licence, _), (rest, crates) in sorted(groups.items(), key=lambda g: (g[0][0], -len(g[1][1]), g[0])):
        parts.append("\n".join([RULE, f"{licence} licence:", "", *(f"- {c}" for c in crates), "", rest]))
    for note, crates in extra.items():
        parts.append("\n".join([RULE, f"Also said by {', '.join(crates)}:", "", note]))
    OUT.mkdir(exist_ok=True)
    (OUT / "linked.txt").write_text("\n\n".join(parts) + "\n", encoding="utf-8")
    (OUT / "not-linked.txt").write_text(
        "".join(f"{p['name']} {p['version']}\n" for p in left), encoding="utf-8")


if __name__ == "__main__":
    main()
