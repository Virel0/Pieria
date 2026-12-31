# Security

## Reporting a vulnerability

Report it privately through GitHub's private vulnerability reporting: on this repository, open
**Security → Report a vulnerability**. Please don't open a public issue, pull request or
discussion about it.

Say what is affected, how to reproduce it, and what an attacker gains. If a media file
triggers it, attach the smallest file that does, made for the report; never send a file from a
real library. The report stays private between you and the maintainer until a fix is released.

Fixes go into the next release. Only the latest release is supported.

## What Pieria does with what it's given

Pieria reads media files and writes what it is asked to: a description of a file, a repackaged
stream, decoded or encoded audio and video. Every file it reads is treated as hostile.

- **No network.** No part of Pieria opens a connection. The app using it hands it the bytes to
  read, and CI refuses any dependency that brings HTTP, TLS or other network code.
- **No telemetry**, analytics, crash reports or update checks. Pieria doesn't log or print: it
  returns errors and progress to the app using it. Errors name the problem and where in the
  file it is, never the file's path, title or tags.
- **Writes only where told.** Pieria writes only to the output the app gives it, and never
  renames, moves or deletes an input.
- **No panics on input.** Outside tests, code may not unwrap, expect, panic or index without a
  check; sizes and offsets use checked arithmetic; memory, element counts, nesting and run time
  are capped by limits the app can tighten.
- **Unsafe code** is used in four places, where each use carries a comment saying why it holds:
  the crates that call graphics drivers (`pieria-gpu`, `pieria-vaapi`, `pieria-nvenc`), the vector
  code of codecs and scaling (their `simd` modules), the picture memory that decoding threads
  share, and `pieria-lock`'s calls to the kernel. Every other crate forbids it, as does the command
  itself.
- **Fuzzing.** Every parser and decoder has a fuzz target, and each crash found becomes a test.
- **No DRM.** Copy-protected media is refused, never decrypted.
- **Dependencies** are few, pinned, permissively licensed, free of telemetry, and checked in CI
  against RustSec's advisory database.

## The command's lock

On Linux, the `pieria` command locks itself in before it reads a byte of a file
([`docs/decisions/locked-in.md`](docs/decisions/locked-in.md)). If a hostile file does turn a
decoder, what it can reach is this:

| | Covered | Not covered |
|---|---|---|
| Files | It opens only the job's inputs (to read) and outputs. | Whether other files exist, their sizes and times. In a folder the job writes in, every file. |
| Network | No socket of any kind; with an NVIDIA card, one kind that can reach nothing. | |
| Programs | None can be started, and no other process read or traced. | |
| Privileges | None can be gained. | |
| GPU jobs | As above, but the driver's files can be read and its devices used. | The kernel's own graphics driver, which the job talks to. |
| Memory, time | | Pieria's limits, not the lock, cap these. |

- The files need Linux 6.2 or later with Landlock turned on (5.13 or later for all but emptying a
  file). The rest needs seccomp, which containers usually allow.
- `pieria lock` prints which parts are on where it runs. Where a part is missing, commands run
  without it; `pieria --require-lock COMMAND ...` refuses to instead, with status 6.
- On other systems nothing is locked, and `pieria lock` says so.
- **The library crates lock nothing**, as a lock would hold the app that calls them too. For files
  from people you don't trust, run `pieria` as a process of its own.
