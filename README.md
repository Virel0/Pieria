# Pieria

A media engine in Rust for [Melete](https://github.com/Virel0/Melete),
[Mneme](https://github.com/Virel0/Mneme) and [Aoide](https://github.com/Virel0/Aoide), written
from the published specifications. It reads, repackages, decodes and encodes the media those apps
use, and nothing more.

Version 0.1.0 is the first release ([`CHANGELOG.md`](CHANGELOG.md)). The
[command-line tool](crates/pieria-cli/src/main.rs) can describe a file, list keyframes, remux
streams into HLS or Matroska, convert audio and transcode video. Before 1.0 its commands and
their output may change between minor versions. Support varies by container, codec and
hardware. The move from ffprobe to Pieria in Melete is
[tracked here](https://github.com/Virel0/Pieria/issues/473).

For example, `pieria probe FILE` prints a JSON report of the file and its streams.
`pieria keyframes FILE` lists the seek points for its first video stream. The
[probe crate](crates/pieria-probe/) exposes the same information to Rust callers.
`pieria identify FILE` says what a file really is, whatever its name.

- No network code, no telemetry, no logging: the app using Pieria hands it the bytes and decides
  what to show ([`SECURITY.md`](SECURITY.md)).
- Every file is treated as hostile: no panics on input, limits on what a file can make large,
  fuzzing for every parser.
- On Linux the command locks itself in before it reads a file: no other files, no network, no
  programs ([`docs/decisions/locked-in.md`](docs/decisions/locked-in.md)).
- Video work goes to the GPU first, on NVIDIA, AMD and Intel.
- The rules and the reasons for them are in [`docs/decisions/`](docs/decisions).

## Licence

GPL-3.0-or-later ([`LICENSE`](LICENSE)), with an additional permission to ship through app stores
whose terms add usage restrictions ([`LICENSE-EXCEPTION`](LICENSE-EXCEPTION)). Dependencies are
permissively licensed only. The font built in for burned-in subtitles, Noto Sans, is under the
SIL Open Font License 1.1 ([`crates/pieria-ass/fonts/OFL.txt`](crates/pieria-ass/fonts/OFL.txt));
[`docs/decisions/dependency-licences.md`](docs/decisions/dependency-licences.md) lists what is
built in and translated, with its licence.

## Patents

The licence covers copyright only: it grants no patent licence. Some formats Pieria handles,
such as H.264, HEVC, VC-1, AAC and the DTS extensions, are covered by patents in some countries;
others, such as AV1, VP8, VP9 and Opus, come with royalty-free patent grants. Patent law differs from
country to country, and whether a use needs a licence depends on where and how it happens.
Whoever builds, ships or uses Pieria is responsible for any patent licence that use needs. This
isn't legal advice; the reasoning is in
[`docs/decisions/patents.md`](docs/decisions/patents.md).
