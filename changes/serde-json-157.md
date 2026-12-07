### Security

- `serde_json` 1.0.154 → 1.0.157 in `pieria-cli` and the fuzz workspace, for RUSTSEC-2026-0649
  and RUSTSEC-2026-0650. Pieria writes JSON and reads it back only in tests and the `probe` fuzz
  target, from its own output, and never uses `RawValue`; the update clears `cargo deny`, which
  fails on any advisory.
