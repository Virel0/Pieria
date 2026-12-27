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
artifact expires after seven days.

Use a trusted copy of the verifier with Python 3.11 or newer and a
current authenticated GitHub CLI. Put only those three regular files
in a private directory under your control. Keep them unchanged. Verify
against a reviewed tag and full commit from outside the download.

    python3 -B release/verify.py DIRECTORY TAG COMMIT

The verifier queries GitHub for the public artifact digests. Do not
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
