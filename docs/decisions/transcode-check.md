Decision: Run a generated AVC or Main 10 HEVC input through a specific
decoder and encoder pair before relying on a hardware path. For example,
on a Linux runner with an Intel render node available to the current user,

    python3 -B bench/transcode_check.py target/release/pieria --api vaapi --input hevc10
    python3 -B bench/test_transcode_check.py

Repeat with --input avc, --api vulkan where supported, and --api cpu for
a software comparison. An optional --device gives the same ordinal to
both interfaces. Verify the physical device separately when necessary.
Do not grant the runner full access to the host to run the check.

The check needs FFmpeg with libx264 and libx265 and ffprobe. Use a trusted
build under the runner's control. --sha256 can require its expected
digest before running it. The probe encodes six seconds of synthetic
640 by 360 SDR video at 24 fps as H.264 transport segments, then starts
again at four seconds. Both reported APIs must match the request.
FFmpeg independently decodes every segment. Require 48 frames per
two-second cut, including the seek, whose cut must begin at the same
time as the full run's. Exit status 1 means no usable result
was established, including when tools or drivers are missing.

Why: A capability list cannot show that a real conversion stays on
the selected device. Report just the digest, requested path, input type,
pass status and whole-job timings in milliseconds. Avoid device names,
free-form logs and media paths. Compare repeated runs on the same quiet
machine. The check says nothing about scaling, tone mapping, audio,
picture quality or sustained throughput at a different resolution.

Date: 2026-12-26
