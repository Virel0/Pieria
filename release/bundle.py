"""Stage a trusted Linux build together with its exact tracked sources.

The caller must verify the release tag and the commit, then build from
the clean checkout. This step does not authenticate or publish anything.
"""
import argparse
import gzip
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile

import stage


def command(*args):
    # Replacement objects and lazy downloads have no place in a release checkout.
    return ["git", "--no-replace-objects", "--no-lazy-fetch", *args]


def git(root, *args):
    return subprocess.run(command(*args), cwd=root, check=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout


def tracked(root, commit):
    if (not re.fullmatch("[a-f0-9]{40}|[a-f0-9]{64}", commit)
            or git(root, "rev-parse", "--verify", "HEAD").strip() != commit.encode()
            or git(root, "status", "--porcelain", "--untracked-files=normal")):
        raise ValueError("expected the clean release checkout")
    files = []
    for record in git(root, "ls-tree", "-rz", "--full-tree", commit).split(b"\0"):
        if not record:
            continue
        meta, path = record.split(b"\t", 1)
        mode, kind, oid = meta.split()
        name = path.decode()
        if (kind != b"blob" or mode not in (b"100644", b"100755")
                or any(part in ("", ".", "..") for part in name.split("/"))
                or "\\" in name or not name.isprintable()):
            raise ValueError("expected regular tracked files")
        files.append((name, int(mode, 8) & 0o777, oid))
    required = {"Cargo.toml", "Cargo.lock", "LICENSE", "LICENSE-EXCEPTION", "rust-toolchain.toml"}
    if not required.issubset(name for name, _, _ in files):
        raise ValueError("missing release inputs")
    return files


def write_sources(root, files, path):
    # Stream the exact blobs in tree order. Ignore local files, timestamps,
    # export attributes, checkout filters and the builder's umask.
    with path.open("xb") as stream, gzip.GzipFile(
        fileobj=stream, filename="", mode="wb", mtime=0
    ) as compressed, tarfile.open(
        fileobj=compressed, mode="w|", format=tarfile.USTAR_FORMAT
    ) as archive, subprocess.Popen(
        command("cat-file", "--batch"), cwd=root, stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
    ) as git_blobs:
        for name, mode, oid in files:
            git_blobs.stdin.write(oid + b"\n")
            git_blobs.stdin.flush()
            found, kind, size = git_blobs.stdout.readline().split()
            if found != oid or kind != b"blob":
                raise ValueError("missing tracked file")
            info = tarfile.TarInfo("pieria/" + name)
            info.mode = mode
            info.size = int(size)
            archive.addfile(info, git_blobs.stdout)
            if git_blobs.stdout.read(1) != b"\n":
                raise ValueError("incomplete tracked file")
        git_blobs.stdin.close()
        if git_blobs.wait() != 0:
            raise ValueError("source read failed")


def bundle(binary, tag, arch, commit, destination):
    files = tracked(stage.ROOT, commit)
    destination.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(dir=destination) as temp:
        build = Path(temp) / "build"
        stage.stage(binary, tag, arch, build)
        source = build / f"pieria-{tag}-source-{commit}.tar.gz"
        write_sources(stage.ROOT, files, source)
        with source.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        sums = build / "SHA256SUMS"
        with sums.open("a", encoding="ascii", newline="\n") as out:
            out.write(f"{digest}  {source.name}\n")
        # A failed build must never leave a completed manifest behind.
        for item in sorted(build.iterdir(), key=lambda item: item == sums):
            os.rename(item, destination / item.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("tag")
    parser.add_argument("arch", choices=stage.MACHINES)
    parser.add_argument("commit", help="full verified release commit")
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    try:
        bundle(args.binary, args.tag, args.arch, args.commit, args.destination)
    except (OSError, KeyError, ValueError, tarfile.TarError, subprocess.SubprocessError):
        parser.exit(1, "Bundle failed. Discard partial output and check the checkout and build.\n")
