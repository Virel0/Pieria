"""Stage a trusted native Linux CLI build. Never fetch, install or publish."""
import argparse
import gzip
import hashlib
import io
from pathlib import Path
import re
import subprocess
import tarfile
import tomllib


ROOT = Path(__file__).resolve().parent.parent
MACHINES = {"x86_64": 62, "aarch64": 183}


def check_header(data, arch):
    # Only little-endian 64-bit executables or position-independent builds.
    if (len(data) < 64 or data[:7] != b"\x7fELF\x02\x01\x01"
            or int.from_bytes(data[16:18], "little") not in (2, 3)
            or int.from_bytes(data[18:20], "little") != MACHINES[arch]):
        raise ValueError("wrong binary format or architecture")


def check_tag(tag, version):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag) or tag != f"v{version}":
        raise ValueError("expected the workspace version with a leading v")


def write_package(destination, name, entries):
    destination.mkdir(mode=0o700)
    path = destination / f"{name}.tar.gz"
    with path.open("xb") as stream, gzip.GzipFile(
        fileobj=stream, filename="", mode="wb", mtime=0
    ) as compressed, tarfile.open(
        fileobj=compressed, mode="w|", format=tarfile.USTAR_FORMAT
    ) as archive:
        for filename, data in entries.items():
            info = tarfile.TarInfo(filename)
            info.mode = 0o755 if filename == "pieria" else 0o644
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    # Verify the bytes that a consumer would actually receive.
    with tarfile.open(path, "r:gz") as archive:
        if archive.getnames() != list(entries):
            raise ValueError("unexpected archive layout")
        for member in archive:
            if not member.isfile() or archive.extractfile(member).read() != entries[member.name]:
                raise ValueError("archive comparison failed")
    with (destination / "SHA256SUMS").open("x", encoding="ascii", newline="\n") as out:
        for filename, content in ((path.name, path.read_bytes()), ("pieria", entries["pieria"])):
            out.write(f"{hashlib.sha256(content).hexdigest()}  {filename}\n")


def stage(binary, tag, arch, destination):
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["workspace"]["package"]["version"]
    check_tag(tag, version)
    if binary.is_symlink() or not binary.is_file():
        raise ValueError("expected a regular build output")
    data = binary.read_bytes()
    check_header(data, arch)

    def output(command):
        return subprocess.run([binary.resolve(), command], check=True, timeout=15, env={},
                              stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL).stdout

    if output("--version").strip() != f"pieria {version}".encode():
        raise ValueError("CLI version does not match the workspace")
    notices = output("licences")
    if not notices.strip() or data != binary.read_bytes():
        raise ValueError("notices missing or binary changed")
    entries = {"pieria": data, "LICENSE": (ROOT / "LICENSE").read_bytes(),
               "LICENSE-EXCEPTION": (ROOT / "LICENSE-EXCEPTION").read_bytes(),
               "NOTICES": notices}
    write_package(destination, f"pieria-{tag}-linux-{arch}", entries)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("tag")
    parser.add_argument("arch", choices=MACHINES)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    try:
        stage(args.binary, args.tag, args.arch, args.destination)
    except (OSError, KeyError, ValueError, tarfile.TarError, subprocess.SubprocessError):
        parser.exit(1, "Staging failed. Check the trusted build, version, architecture and new output directory.\n")
