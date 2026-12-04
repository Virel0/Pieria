Decision: Pieria has no network code: no crate in it opens a connection or speaks HTTP or TLS,
and `deny.toml` keeps such crates out of the build. The host app hands Pieria the bytes to read.
Pieria sends no telemetry, analytics, crash reports or update checks, and it doesn't log or
print: it returns errors and progress, and the host decides what to show. Its errors say what is
wrong and where in the file, never the file's path, title or tags.

Why: Pieria handles people's media libraries; nothing about them should leave the machine
through it, as with Melete.

Date: 2026-12-04
