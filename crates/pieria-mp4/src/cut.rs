//! Files cut short, as a download that stopped: the movie comes first and lists samples the
//! file no longer holds.

use pieria_core::{Error, Limits, Source};

use crate::atom::read_header;
use crate::{Movie, Track, samples};

impl Movie {
    /// Where the file ends, if reading its samples `ended` as it does in a file cut short: past
    /// the file's end, where its last top-level atom runs on too; or, in a fragmented file, with
    /// every sample there of the tracks read, as the next fragments are of others. In a whole
    /// file the same error is damage, and samples may follow it.
    pub fn cut_short<S: Source + ?Sized>(
        &self,
        source: &S,
        ended: &Result<(), Error>,
        limits: &Limits,
    ) -> Option<u64> {
        let size = source.size()?;
        let cut = match ended {
            // Without fragments the movie lists every sample, and none was missing.
            Ok(()) => self.fragmented && self.last_atom(source, size, limits) == Last::RunsOn,
            Err(Error::Truncated { at }) => {
                *at >= size && self.last_atom(source, size, limits) != Last::Whole
            }
            Err(_) => false,
        };
        cut.then_some(size)
    }

    /// Where the file ends, if its last top-level atom runs on past it, whether or not samples
    /// are missing. A few bytes after the last atom don't tell a cut from bytes left behind.
    pub fn ends_early<S: Source + ?Sized>(&self, source: &S, limits: &Limits) -> Option<u64> {
        let size = source.size()?;
        (self.last_atom(source, size, limits) == Last::RunsOn).then_some(size)
    }

    fn last_atom<S: Source + ?Sized>(&self, source: &S, size: u64, limits: &Limits) -> Last {
        let (mut at, mut step) = (0, 0);
        // Whether a fragment waits for its data. Files that store the data first don't say; where the
        // movie lists samples itself, the first data is theirs.
        let listed = |t: &Track| samples(&t.sample_tables).is_ok_and(|mut s| s.next().is_some());
        let mut own = self.tracks.iter().any(listed);
        let (mut waiting, mut data_first) = (false, false);
        while at < size {
            step += 1;
            if limits.elements(step, at).is_err() {
                return Last::Whole;
            }
            match read_header(source, at) {
                Ok(header) => {
                    match &header.kind {
                        b"moof" => waiting = !data_first,
                        b"mdat" => {
                            data_first |= !waiting && !std::mem::take(&mut own);
                            waiting = false;
                        }
                        _ => {}
                    }
                    match header.end {
                        Some(end) => at = end,
                        None => return Last::Whole,
                    }
                }
                Err(Error::Truncated { .. }) if size - at < 8 => return Last::Bytes,
                Err(Error::Truncated { .. }) => return Last::RunsOn,
                Err(_) => return Last::Whole,
            }
        }
        if at > size || waiting {
            Last::RunsOn
        } else {
            Last::Whole
        }
    }
}

/// How the top-level atoms end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    /// Where the file does, or not as a cut leaves them.
    Whole,
    /// With fewer bytes than an atom's header takes.
    Bytes,
    /// Past the file's end, or with a fragment whose data was to come next.
    RunsOn,
}

#[cfg(test)]
mod tests;
