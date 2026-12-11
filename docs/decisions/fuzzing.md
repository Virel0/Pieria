Decision: Parsers and decoders are fuzzed with cargo-fuzz and libFuzzer, in `fuzz/`, a workspace
of its own on a dated nightly Rust. Every pull request fuzzes every target for a minute, and a
single `fuzz` check, which passes only when every target's run passed, is required on main, so a
new or renamed target is covered without changing the rules; docs-only pull requests run them too
rather than wait for checks that never start; main fuzzes each for ten minutes a night and keeps the corpus
between runs. Only
main's runs keep the corpus, and a crashing input is uploaded for 30 days. cargo-fuzz,
libfuzzer-sys and arbitrary were vetted first: MIT or Apache-2.0, maintained by the rust-fuzz
group, no telemetry, nothing fetched beyond their sources. libFuzzer itself, built into the fuzz
targets only, is under the permissive NCSA licence, which is therefore on the allowed list.

Why: Fuzzing is how a parser of untrusted files finds the inputs nobody thought to test. Keeping
it in its own workspace keeps nightly-only code out of Pieria's build.

Date: 2026-12-04
