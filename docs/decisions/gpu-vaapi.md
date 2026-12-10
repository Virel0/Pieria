Decision: Pieria reaches AMD and Intel GPUs through VA-API with bindings of its own, in the
`pieria-vaapi` crate. They are translated by hand from libva's public headers, `va/va.h` and
`va/drm/va_drm.h` of the intel/libva repository at tag 2.24.1 (commit 710eb465c627, VA-API 1.24),
MIT-licensed with Intel's notice kept in the Rust file. Only what Pieria uses is declared, and the
structures' sizes and field offsets are checked at build time against the values the headers give
on x86-64 Linux. No bindings crate and no bindgen: Pieria loads `libva.so.2` and `libva-drm.so.2`
itself at run time with `libloading` 0.8 (already in the build through `ash`). Nothing else is
read to write this code: not the drivers' sources (Mesa, Intel's media driver) and not other
projects' VA-API code; libva's headers and documentation, the codec specifications, and drivers'
answers observed as a black box.

`pieria-vaapi` opens each DRM render node (`/dev/dri/renderD128` and up, at most 64, in the
order of their numbers), gets libva's display for it with `vaGetDisplayDRM`, turns libva's own
messages to standard error off (null error and info callbacks), starts the driver with
`vaInitialize`, and terminates the display before the node's file is closed, on every path. A list
a driver fills is sized from the driver's own `vaMaxNum*` answer, refused above 512 entries, and
the count it writes back is checked against the room given; the driver's description of itself
is read up to 256 bytes. Every call into libva is in one module, each `unsafe` block saying what
makes it sound; the report is built from the answers through a safe `Driver` trait, which tests
and a fuzz target answer with made-up values.

`pieria gpu` reports VA-API beside Vulkan, in a `vaapi` field: whether libva loaded, and for each
render node its PCI address, whether its driver started (and why not), the VA-API version, the
driver's description, and each profile it lists (at most 128) with what it does with it (at most
32 entrypoints: decode, encode, video processing) and, for decoding, the picture formats and the
largest picture it takes. The exit status is 0 when a VA-API driver started, even where Vulkan
has no device.

Why: `gpu-per-device.md` makes VA-API the path on GPUs whose drivers don't offer Vulkan Video by
default, such as Intel's Gen11 graphics and AMD's integrated Raphael graphics, where it decodes
more codecs than Vulkan would even behind Mesa's debug switches. libva's headers are MIT and
small enough to translate the part Pieria uses, as the NVENC bindings are (`nvenc.md`), which
keeps the code Pieria's own and adds no dependency. Loading at run time lets machines without
libva run Pieria and say so. A host picks a node from the report, so it lists each one with its
driver's answers rather than one verdict.

Date: 2026-12-09
