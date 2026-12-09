Decision: Pieria calls Vulkan through `ash` 0.38.0 (bindings generated from the Vulkan 1.3.281
registry), with its default features off and only `loaded` on, so the system's Vulkan library is
loaded when Pieria first asks for a GPU rather than linked at build time. That brings `libloading`
0.8, which does the loading, and the two small crates it builds on: `cfg-if` on Unix and
`windows-link` on Windows (never built for Pieria's targets, but listed in `Cargo.lock`). Pieria
doesn't use ash's own wrappers for calls that return lists: it asks for the count, bounds it with
`Limits` and a fixed cap (64 devices, 1,024 extensions per device, 256 queue families, 256 format
entries per query, of which the report names at most 32 distinct formats), then asks for the items,
so a driver can't make it allocate or work without limit. The report says when it left devices,
extensions or formats out. ash replaces a function the loader lacks with a stub that panics, so
Pieria checks each extension function is there before using it. Vulkan Video parts newer than ash's
registry (VP9 decoding and AV1 encoding) are declared in Pieria's own code from the Khronos
registry: the structure layouts, structure type values and codec operation bits, with the
structures' sizes checked at build time. All calls into Vulkan are in `pieria-gpu`'s `vulkan`
module, each `unsafe` block saying which of Vulkan's valid-usage rules it meets; the rest of the
crate gets the answers as plain values and treats them as untrusted.

Why: Vulkan Video is the first GPU path (`gpu-per-device.md`), and writing Vulkan's thousands of
declarations by hand would be slower and more error-prone than generated bindings. ash is MIT OR
Apache-2.0, libloading ISC, cfg-if and windows-link MIT OR Apache-2.0; none has telemetry or network
code, and they read nothing but the Vulkan library they load. ash is bindings only, with `unsafe`
throughout as any binding must be; libloading's `unsafe` wraps the platform's dlopen, dlsym and
dlclose. ash's last release was 0.38.0 in April 2024, so the few newer structures are written here
rather than waiting for one. Loading at run time means a machine without a GPU, or the static musl
builds, still run Pieria, which then reports that no Vulkan library is there; a GPU build must be
dynamically linked, as a static musl binary can't load libraries.

Date: 2026-12-08
