### Added

- Maintainers can request GitHub attestations for a reviewed Linux x86-64 release tag.
  A separate read-only job checks the build, source archive and manifest against the
  new signed bundle and the public service before reporting the CLI digest for review.
