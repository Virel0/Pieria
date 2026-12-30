//! Files cut short, as a download that stopped or a recording that was interrupted: a job that
//! writes segments ends where the file does, and says so (`docs/decisions/files-cut-short.md`).

use std::io::{self, Write};
use std::sync::OnceLock;

use pieria_core::{Error, Limits, Source};
use pieria_probe::Container;
use pieria_remux::{File, cut_short, ends_early};

use crate::transcode::reading::Read;
use crate::{Failure, failure};

/// That `source`, its frames read to the end without an error, is all there, for a job that writes
/// one whole file ([`pieria_remux::whole`]).
pub(crate) fn whole<S: Source + Sync>(source: &S, limits: &Limits) -> Result<(), Failure> {
    let report = match pieria_probe::probe(source, limits) {
        // Not a container, as a subtitle file isn't.
        Err(Error::Unsupported { .. }) => return Ok(()),
        report => report.map_err(failure)?,
    };
    match report.container {
        Container::Matroska
        | Container::WebM
        | Container::Mp4
        | Container::QuickTime
        | Container::Asf => {
            let read = Read::open(source, &report.container, limits)?;
            pieria_remux::whole(source, &read.file(), limits).map_err(failure)
        }
        // The others don't say how long they are.
        _ => Ok(()),
    }
}

/// Where a reading met the end of a file cut short, if it did.
#[derive(Debug, Default)]
pub(crate) struct Cut(OnceLock<u64>);

impl Cut {
    /// How reading the frames of `file` `ended`, a file cut short being read to its end.
    pub(crate) fn ends<S: Source + ?Sized>(
        &self,
        source: &S,
        file: &File<'_>,
        ended: Result<(), Error>,
        limits: &Limits,
    ) -> Result<(), Error> {
        match cut_short(source, file, &ended, limits) {
            Some(at) => {
                // Set once, by the thread that reads.
                let _ = self.0.set(at);
                Ok(())
            }
            None => ended,
        }
    }

    /// The byte the file ends at, where a reading met it.
    pub(crate) fn at(&self) -> Option<u64> {
        self.0.get().copied()
    }

    /// Says on standard error that the file was cut short, if it was, and gives where: where a job
    /// read to its end, and where what's missing is of a track read apart, or was to come after
    /// them all.
    pub(crate) fn tell<S: Source + ?Sized>(
        &self,
        source: &S,
        file: &File<'_>,
        limits: &Limits,
    ) -> Option<u64> {
        let at = self.at().or_else(|| ends_early(source, file, limits))?;
        // The segments are written whether or not anybody hears of it.
        let _ = writeln!(
            io::stderr().lock(),
            "pieria: the file is cut short, at byte {at}: the segments end there"
        );
        Some(at)
    }
}
