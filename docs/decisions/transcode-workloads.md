Decision: Measure a short HD conversion and a one-minute conversion
alongside the short 360-line video check. Use the same trusted binary
on an otherwise quiet machine. For example, on an Intel Linux machine
with VA-API access to the intended render node,

    python3 -B bench/transcode_check.py target/release/pieria --api vaapi --input hevc10 --workload hd --require-realtime
    python3 -B bench/transcode_check.py target/release/pieria --api vaapi --input hevc10 --workload minute --require-realtime

Repeat with --input avc and compare with --api cpu. The default smoke
check stays at 640 by 360. Both new workloads convert generated SDR
1920 by 1080 video at 24 fps to 1280 by 720 H.264. Generate six seconds
for hd and sixty for minute. Start again at the last two-second cut.
Verify every cut independently, including the one produced after seeking.
Keep the existing process time limit of 120 seconds per invocation.

Compare the full conversion time with the video's duration and compare
the seek time with two seconds, before rounding to milliseconds. Include
process launch and file output. Exclude fixture creation and verification.
The two timing results are informational unless --require-realtime is
present. When required, a valid but slow run retains both times and
returns failure. A missing result can also mean a tool or driver failed.

Why: A short low-resolution run cannot show whether a machine can sustain
a typical HD preview or catch up after seeking. Whole-job times describe
average throughput. They cannot establish per-cut latency, thermal
stability over a movie, remote buffering, visual fidelity or audio sync.
A matching API does not identify the physical GPU. Keep driver details,
device names, local file names and raw command output out of the report.

Date: 2026-12-26
