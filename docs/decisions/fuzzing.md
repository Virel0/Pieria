Decision: Parsers and decoders are fuzzed with cargo-fuzz and libFuzzer, in `fuzz/`, a workspace
of its own on a dated nightly Rust. Each pull request that touches code fuzzes every target for
a minute; main fuzzes each for ten minutes a night and keeps the corpus between runs. Only
main's runs keep the corpus, and a crashing input is uploaded for 30 days. cargo-fuzz,
libfuzzer-sys and arbitrary were vetted first: MIT or Apache-2.0, maintained by the rust-fuzz
group, no telemetry, nothing fetched beyond their sources. libFuzzer itself, built into the fuzz
targets only, is under the permissive NCSA licence, which is therefore on the allowed list.

Why: Fuzzing is how a parser of untrusted files finds the inputs nobody thought to test. Keeping
it in its own workspace keeps nightly-only code out of Pieria's build.

Date: 2026-12-04
