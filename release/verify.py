"""Verify a downloaded Linux x86-64 package against the reviewed tag and commit.

Use this script from a trusted checkout, and an isolated, private directory.
Only GitHub's attestation service is queried. Never execute or extract the CLI.
"""
import argparse
import hashlib
from pathlib import Path
import re
import subprocess
import tarfile

import stage


REPO = "Virel0/Pieria"
WORKFLOW = f"{REPO}/.github/workflows/attest-linux.yml"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def attest(path, tag, commit):
    subprocess.run([
        "gh", "attestation", "verify", str(path.resolve()), "--hostname", "github.com",
        "--repo", REPO, "--signer-workflow", WORKFLOW, "--signer-digest", commit,
        "--source-ref", f"refs/tags/{tag}", "--source-digest", commit,
        "--predicate-type", "https://slsa.dev/provenance/v1", "--deny-self-hosted-runners",
    ], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        check=True, timeout=90)


def binary_digest(path):
    # Inspect only an authenticated package, without writing its members to disk.
    with tarfile.open(path, 'r:gz') as archive:
        for name in ("pieria", "LICENSE", "LICENSE-EXCEPTION", "NOTICES"):
            member = archive.next()
            mode = 0o755 if name == "pieria" else 0o644
            if (member is None or not member.isfile() or member.name != name
                    or member.mode != mode or member.size <= 0):
                raise ValueError("unexpected archive entry")
            if name == "pieria":
                with archive.extractfile(member) as stream:
                    header = stream.read(64)
                    stage.check_header(header, "x86_64")
                    result = hashlib.sha256(header)
                    while block := stream.read(1024 * 1024):
                        result.update(block)
        if archive.next() is not None:
            raise ValueError("unexpected trailing entry")
    return result.hexdigest()


def verify(directory, tag, commit):
    if (not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag) or tag == "v0.0.0"
            or not re.fullmatch("[a-f0-9]{40}", commit)):
        raise ValueError("expected the full release tag and commit")
    package = directory / f"pieria-{tag}-linux-x86_64.tar.gz"
    source = directory / f"pieria-{tag}-source-{commit}.tar.gz"
    sums = directory / "SHA256SUMS"
    subjects = (sums, package, source)
    if (directory.is_symlink() or set(directory.iterdir()) != set(subjects)
            or any(f.is_symlink() or not f.is_file() for f in subjects)
            or sums.stat().st_size > 1024):
        raise ValueError("unexpected release contents")
    expected = [digest(f) for f in subjects]
    for item in subjects:
        attest(item, tag, commit)
    if expected != [digest(f) for f in subjects]:
        raise ValueError("changed during verification")
    binary = binary_digest(package)
    manifest = (f"{expected[1]}  {package.name}\n{binary}  pieria\n"
                f"{expected[2]}  {source.name}\n")
    if sums.read_bytes() != manifest.encode("ascii"):
        raise ValueError("checksum mismatch")
    return binary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("tag")
    parser.add_argument("commit")
    args = parser.parse_args()
    try:
        print(verify(args.directory, args.tag, args.commit))
    except (OSError, ValueError, EOFError, tarfile.TarError, subprocess.SubprocessError):
        parser.exit(1, "Release verification failed. Do not use these files.\n")
