Decision: `pieria probe-source` and `pieria keyframes-source [STREAM]` use a host-provided
source of known length. Each process handles a single file. The host sends the length in
bytes as an unsigned 64-bit big-endian integer on standard input. On standard output,
ASCII R followed by an unsigned 64-bit offset and an unsigned 32-bit count, both big-endian,
requests a range. The command flushes each request before reading the answer. The count
is 1 to 262144 bytes and the range ends at or before the file length. The host supplies
exactly that many bytes on standard input, then flushes. Only one request is outstanding.

ASCII J on standard output introduces the same JSON line as the corresponding local
command. The response ends at EOF. Accept it only after the command exits successfully.
Closing input early aborts a read with status 3. An output failure gives status 1. The other
statuses follow the local commands. A host must check the ranges, serve verified bytes from
the same file for the lifetime of the command, and bound elapsed time, aggregate traffic,
request count and the size of the result. On a missing range the host may wait within
its budget or close the input pipe. Filling holes with zeros could give an incorrect report.

Why: A temporary or remote file can be read at offsets without making a full local copy.
The host controls the network, credentials and cache. The engine sees only the file length
and requested bytes. Existing file commands keep their ordinary one-line JSON output.

Date: 2026-12-21
