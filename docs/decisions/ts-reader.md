Decision: Pieria reads MPEG transport streams with its own reader, `pieria-ts`, written from
ITU-T H.222.0 (the 08/2023 edition, freely downloadable; the 2025 edition sits behind an ITU
account). It finds 188- or 192-byte packets by three sync bytes in a row, reads the program
tables with their CRCs checked, and takes timestamps from PES packet headers. It reads the first
16 MiB for the tables and each stream's first time and the last 4 MiB for each stream's latest;
random access points need the whole file. The 4-byte prefix on `.m2ts` packets is stepped over,
not read, as its layout belongs to the licensed Blu-ray specification. Scrambled streams are
refused; a packet that has lost its sync byte is stepped over, as damaged recordings hold some.
Where bytes were lost or added, the packets are found again where three follow one another. Where
they lie is settled anew every 32 packets' length of the file, from the bytes there alone.

Why: Melete's libraries hold recordings and Blu-ray rips in transport streams. H.222.0 is free
and its patents have expired, and no permissively licensed Rust crate reads the tables and
timestamps within Pieria's limits. Reading only the ends of the file keeps a probe quick on a
large recording. A copy that starts part way must read the packets that one from the file's start does,
which a walk that carried its place along from the start couldn't promise.

Date: 2026-12-04
