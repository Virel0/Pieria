# Contributing to Pieria

Thanks for helping. Pieria reads media files from anywhere for apps people trust with their
libraries, so the rules below are strict on purpose: no file may crash it, nothing may leave
the machine through it, and its code stays its own.

Open an issue before a large change, so the design can be agreed first. Report security
problems privately, as [`SECURITY.md`](SECURITY.md) says.

## Layout

| Path | What |
|------|------|
| `crates/` | One crate per part of the engine, named `pieria-*` |
| `crates/pieria-checks/` | Checks on the repository itself (file length, comments, decisions) |
| `docs/decisions/` | Every rule Pieria follows, and why |
| `changes/` | Changelog entries waiting for a release |

## Checks

Every pull request must pass:

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cargo deny check
```

The workspace lints (in `Cargo.toml`) fail any `unwrap`, `expect`, `panic!` or unchecked
indexing outside tests, `unsafe` without an explicit allowance, a public item without a doc
comment, printing, and a function over 100 lines. `crates/pieria-checks` fails a source file
over 500 lines of code: split it rather than make an exception.

## Rules

- **From the specifications.** Write each format from its published specification. Never copy
  or adapt FFmpeg's code, or that of any library whose licence isn't on the list below; running
  ffmpeg as a black box to make test files or compare results is fine. Two decoders are the
  exception, ported from their makers' own (`docs/decisions/ported-decoders.md`).
- **Tests are the spec.** New behaviour comes with tests that fail without it. Fix the code,
  never the check: no skipped tests, changed assertions, new ignores or looser settings unless
  the change is agreed in the pull request.
- **Hostile input.** Every parser and decoder gets a fuzz target in the pull request that adds
  it, and limits for anything a file can make large.
- **Speed and memory.** A job taken over from ffmpeg is timed against it on the same files; it
  must be at least as fast and use no more peak memory. Put the numbers in the pull request.
- **Test files** are made for the test or come from public sets pinned by checksum. Never use a
  file from a real library, and never commit FFmpeg's FATE samples.
- **A new rule or behaviour** gets a decision: a file in `docs/decisions/` (see its README).
- **A notable change** gets a changelog entry: a file in `changes/` (see its README).
- **No network, no telemetry, no logging.** See [`SECURITY.md`](SECURITY.md).
- **Encryption**, if Pieria ever needs it, uses post-quantum key exchange (hybrid ML-KEM) and
  256-bit keys.
- **Dependencies**: avoid new ones. A new one must be open source, maintained, free of
  telemetry, and under MIT, MIT-0, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD,
  CC0-1.0 or Unicode-3.0 (NCSA too, for libFuzzer in the fuzz targets only); copyleft
  licences, MPL-2.0 included, are refused. Pin it with `=`,
  commit `Cargo.lock`, and say in the pull request why it's needed and how it was vetted
  (licence, upkeep, telemetry, what it reads or sends, `unsafe` use).
- **Comments** say why, not which issue: a comment citing an issue number fails a check. Every
  `pub` item has a doc comment.

## Pull requests

- Keep them small: one change each, ideally under about 1,500 lines.
- Branch from an up-to-date `main`. Commit messages have an imperative first line of 72
  characters at most, and a body saying why.
- Fill in the pull request template: what changed, why, and what you checked.
- Never commit credentials, keys, `target/`, or personal names, paths or addresses. Examples
  and test data use neutral values (`/path/to/...`, `alice`, `192.168.1.10`).

By contributing, you agree that your contributions are licensed under GPL-3.0-or-later with the
additional permission in [`LICENSE-EXCEPTION`](LICENSE-EXCEPTION).
