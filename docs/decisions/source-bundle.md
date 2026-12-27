Decision: Prepare a Linux build and its tracked source in one directory
before signing the release. Use Python 3.11 or later and Git with
--no-lazy-fetch. After verifying the release tag and full commit
independently, check out that commit into a fresh isolated directory,
build the CLI there with the locked release profile and run

    python3 -B release/bundle.py target/release/pieria "$TAG" x86_64 "$COMMIT" new-directory
    python3 -B -m unittest discover -s release

Use aarch64 on the ARM64 builder. Keep the output separate per
architecture. The tag must match the workspace version. Supply the
trusted commit in full, not a branch or abbreviated revision. Only use
the runner's own trusted binary. Staging executes it to read version
and notices. The caller must control the checkout and build environment.

The checkout must be clean. Take regular files directly from Git blobs
in tree order with fixed metadata, retaining executable bits. Require
the workspace manifest, lockfile, toolchain and license texts. Include
all checked-in scripts and tests. Reject symbolic links and submodules.
The source name includes the version and commit. Its SHA-256 digest
joins the archive and executable digests in SHA256SUMS, written last.
Discard all output after any error.

Why: A source bundle must reflect the reviewed revision regardless of
local build files, checkout conversions, timestamps or export filters.
This check covers repository files. The release owner must also review
required third-party source, verify the build came from the approved
revision, and attest the source, binary archive and manifest before
publication. A checksum alone cannot establish that provenance.
This tool never fetches a release, creates a tag or publishes artifacts.

Date: 2026-12-26
