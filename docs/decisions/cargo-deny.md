Decision: CI checks dependencies with cargo-deny alone: known vulnerabilities from RustSec's
advisory database, the licence list, the banned network crates and crates.io as the only source.
It replaces the cargo-audit that Melete uses, as it covers the same advisories. It was vetted
before use: MIT or Apache-2.0, maintained by Embark Studios with releases in the week before, no
telemetry, and it fetches only the advisory database from GitHub and the crates.io index. CI
installs a version out for at least seven days.

Why: One tool for all four checks is less to vet and maintain than two.

Date: 2026-12-04
