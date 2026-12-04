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
- **Unsafe code** is forbidden everywhere except the GPU and platform crates, where each use
  carries a comment saying why it holds.
- **Fuzzing.** Every parser and decoder has a fuzz target, and each crash found becomes a test.
- **No DRM.** Copy-protected media is refused, never decrypted.
- **Dependencies** are few, pinned, permissively licensed, free of telemetry, and checked in CI
  against RustSec's advisory database.
