Decision: Decode one TrueHD access unit with a major sync to identify the channel bed,
sample rate and depth in containers as in raw streams. Read Atmos signalling separately,
so that a failed decode leaves the signal and any container fields available.

Probe the first presentation in a DTS-HD file wrapper, keeping the existing `dts`
container and adding an optional `dts_hd_header` for the timing fields. Count coded
samples, including padding. Skip unrelated chunks by offset, accepting at most 64
directory entries and reading at most 64 KiB from the payload. The first DTS frame
gives the profile and speakers. A core with XCH gains a centre surround in modes 8 and
9. ES mastering alone leaves the DTS core profile and speaker count intact.

Why: A Blu-ray TrueHD stream can lack channel information in the transport headers,
and a channel count alone cannot distinguish an elevated pair from a rear pair.
The DTS-HD wrapper gives the length of a variable-rate stream without reading every
frame. The observations
in `docs/observations/dts-hd-files.md` cover how these files were identified.

Date: 2026-12-21
