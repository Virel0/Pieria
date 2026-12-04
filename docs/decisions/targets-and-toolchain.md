Decision: Pieria builds for x86_64 and aarch64 Linux, for aarch64 tvOS and iOS (devices and
simulators), and for macOS during development. It uses the Rust 2024 edition and the same Rust
version as Melete, pinned in `rust-toolchain.toml` and raised together.

Why: Those are where Melete, Aoide on Linux and Mneme run, and keeping one Rust version across
the ecosystem keeps builds predictable.

Date: 2026-12-04
