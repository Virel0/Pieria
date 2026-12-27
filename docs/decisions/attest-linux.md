Decision: Keep release signing manual and separate from CI. A maintainer
may dispatch the Linux attestation workflow at a reviewed release tag
after the tests and license review. Use the full independently checked
commit as the input. Protect release tags and review workflow changes.
The tag must select that exact commit on main. The development version
v0.0.0 is ineligible.

Build x86-64 on a fresh GitHub runner with the locked release profile.
Pass the exact artifact ID to a second hosted job. Only the second job
can request an identity token and write attestations. It never checks
out the tree or runs the built CLI. Attest the archive, source bundle
and SHA256SUMS. This creates public provenance when deliberately run.
It neither creates a tag nor publishes a GitHub release. The build
artifact and the signed bundle expire from workflow storage after
seven days.

A fresh read-only job downloads the build and the new bundle by their
separate artifact IDs. Check all three subjects twice, first against
that bundle and then through GitHub's public service. A public lookup
alone might be satisfied by an earlier build of the same commit.
The job records the executable digest for review only after both
checks and the package checks succeed. If verification fails, including
a delay in service visibility, stop and rerun the failed check after
investigating. Never publish or install from the signing job alone.

Use a trusted copy of the verifier with Python 3.11 or newer and a
current authenticated GitHub CLI. Put only those three regular files
in a private directory under your control. Keep them unchanged. Verify
against a reviewed tag and full commit from outside the download.

    python3 -B release/verify.py DIRECTORY TAG COMMIT

For a separate check of the same run, add `--proof DIRECTORY` with the
single downloaded bundle in its own directory. This keeps the public
verification step. The verifier queries GitHub for the public artifact digests. Do not
use this command for private media. Require GitHub-hosted provenance
from this repository and workflow for that exact source ref and
revision. Check archive names, CLI architecture and the manifest before
returning the executable digest for a separate pin review. On failure
stop and discard the download. Verify the pin again before use. This
tool does not install, execute or automatically trust new releases.

Why: Separate the unprivileged build from signing. Treat an archive,
its corresponding source and the manifest as one release. A checksum
served beside a file cannot establish its origin. Provenance alone
cannot establish that the reviewed code or its dependencies are safe.

Date: 2026-12-26
