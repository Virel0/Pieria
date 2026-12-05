### Added

- `pieria-cli`: the `pieria` command. `pieria probe FILE` prints the file's report as one line
  of JSON; the exit status says whether the file couldn't be read, isn't one Pieria describes, or
  is damaged.
- `pieria-probe`: an optional `serde` feature, giving the report's types `Serialize` and
  `Deserialize`.
