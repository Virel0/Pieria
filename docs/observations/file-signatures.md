# The signatures `pieria identify` tells files by

Where each comes from: a format's public description, or files its own tools wrote, seen byte
by byte. No other detector's source or signature list was read.

**From public descriptions**

- Media: EBML (RFC 8794), Ogg (RFC 3533), FLAC (RFC 9639), WavPack's file format, Monkey's Audio
  and Musepack (their makers' decoders, `docs/decisions/ported-decoders.md`), RIFF and AIFF,
  Microsoft's ASF specification, Adobe's FLV specification, MPEG start codes (ITU-T H.222.0,
  H.262, H.264, H.265), AV1's temporal delimiter followed by a sequence header (AV1
  specification, 5.3 and 7.5), and what Pieria's own readers of the containers go by.
- Pictures: JPEG (ITU-T T.81), PNG (W3C), GIF87a and GIF89a, TIFF 6.0, WebP (RFC 9649), AVIF
  (AOMedia), BMP (Microsoft's `BITMAPFILEHEADER`), SVG (W3C).
- Fonts: the OpenType specification (`OTTO`, `ttcf`, and a table directory whose search range
  fits its number of tables), WOFF and WOFF2 (W3C).
- Books: EPUB's container (W3C: `mimetype` comes first, uncompressed), PDF (`%PDF-`), DjVu 3.
- Programs: Microsoft's PE format (the real header is where byte 60 says), the ELF
  specification, the Java virtual machine specification (class files are of version 45 or more),
  WebAssembly (W3C).
- Shortcuts: MS-SHLLINK (the header's size and class ID), freedesktop.org's desktop entries.
- Installers: Debian's `deb(5)`, the RPM lead (Linux Standard Base), MS-CFB for the compound file
  that Windows Installer packages and older Office documents share.
- Archives: PKWARE's APPNOTE, RARLAB's RAR 5.0 technical note, `7zFormat.txt`, POSIX `pax`
  (`ustar` at byte 257), gzip (RFC 1952), the .xz file format, Zstandard (RFC 8878), MS-CAB.
- Disc and disk images: ECMA-119 and ECMA-167 (volume descriptors from sector 16 on, `CD001`,
  `NSR02`, `NSR03`), Microsoft's VHD specification and MS-VHDX.
- Text: a script's `#!` (`execve(2)`), an XML file's first element.

**From files written by the format's own tools**

- MPEG-4 Part 2 video without a container starts with the start code of a sequence of objects
  (`B0`), of a layer (`20` to `2F`), or of an object (up to `1F`) with a layer's right after it
  (`docs/observations/mpeg4-part2.md`).
- Apple disk images end with a 512-byte block that starts with `koly` (`hdiutil create`).
- Installer packages and XAR archives start with `xar!` (`pkgbuild`, `xar -c`).
- Universal programs start with `CA FE BA BE` and a count of a few processors where a class
  file has its version; others with `CF FA ED FE`, as in `mach-o/loader.h` and `mach-o/fat.h`.
- `.webloc` files are a property list with a `URL` key, as XML or as `bplist00`.
- bzip2's data starts, after its level, with `1AY&SY`, and an empty file's with
  `17 72 45 38 50 90`.
- HEIF and HEIC are MP4's boxes with a brand of `heic` or a relation of it.

**From common knowledge of the format, not checked against a file or its description**

- Kindle and Mobipocket books have `BOOKMOBI` at byte 60, a Palm database's type and creator.
- JPEG XL's container starts with a box of type `JXL `.
- `.url` files start with `[InternetShortcut]`, registry files with `Windows Registry Editor
  Version` or `REGEDIT4`, and batch files usually with `@echo off`.

One file of each of these kinds, written by a system's own tools, was told right: JPEG, TIFF, GIF,
BMP, HEIC, AVIF, PDF, 7z, tar, gzip, bzip2, xz, Zstandard, ZIP, XAR, installer package, disk image,
ISO 9660 (two writers), UDF, `.webloc` in both forms, `.doc`, `.docx`, `.odt`, a font collection, a
TrueType font and a program. The others were tried only on made-up starts of files.
