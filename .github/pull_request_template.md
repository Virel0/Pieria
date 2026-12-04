## What and why

<!-- What this changes, and why. Link the issue it closes: "Closes #…". -->

## How it was checked

<!-- The tests added (and that they fail without the change), fuzz targets, timings against ffmpeg, and anything run by hand. -->

- [ ] `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` pass
- [ ] Each new parser or decoder has a fuzz target
- [ ] A job taken over from ffmpeg is at least as fast and uses no more memory, with the numbers here
- [ ] A new rule or behaviour has a decision in `docs/decisions/`
- [ ] A new dependency is vetted (licence, upkeep, telemetry, what it reads or sends, unsafe code) and explained here
- [ ] Written from the specifications, not from FFmpeg's code
- [ ] No secrets, personal names, real paths, addresses or files from a real library in code, tests, commits or this text
