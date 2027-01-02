Decision: `pieria probe-source`, `pieria keyframes-source [STREAM]` and
`pieria subtitles-source STREAM --to webvtt` use a host-provided source of known length.
Each process handles a single file. The host sends the length in bytes as an
unsigned 64-bit big-endian integer on standard input. On standard output,
ASCII R followed by an unsigned 64-bit offset and an unsigned 32-bit count, both big-endian,
requests a range. The command flushes each request before reading the answer. The count
is 1 to 262144 bytes and the range ends at or before the file length. The host supplies
exactly that many bytes on standard input, then flushes. Only one request is outstanding.

ASCII J on standard output introduces the result. Probe and keyframes return the
same JSON line as the corresponding local command. Subtitles takes a zero-based
stream index from the report and returns raw UTF-8 WebVTT for an embedded text
track, including the header. The command checks a limit of 8 MiB while rendering.
It exits with status 5 before writing J if the text would exceed that limit.
Extracting the track can involve reads throughout the file and holds the selected
subtitle samples in memory before rendering. The command allows 16 MiB for the
selected samples including their table entries and expanded payloads. Exceeding
that budget also gives status 5 before J. The response ends at EOF. Accept it
only after the command exits successfully.
Closing input early aborts a read with status 3. An output failure gives status 1. The other
statuses follow the local commands. A host must check the ranges, serve verified bytes from
the same file for the lifetime of the command, and bound elapsed time, aggregate traffic,
request count and the size of the result. On a missing range the host may wait within
its budget or close the input pipe. Filling holes with zeros could give an incorrect report.

A bounded check of a whole file (`check-source.md`) uses the same exchange.

Why: A temporary or remote file can be read at offsets without making a full local copy.
The host controls the network, credentials and cache. The engine sees only the file length
and requested bytes. Existing file commands keep their ordinary output.

Date: 2026-12-21
