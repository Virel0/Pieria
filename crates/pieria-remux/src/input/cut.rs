//! Whether a file is cut short, whichever container it is.

use pieria_core::{Error, Limits, Source};

use super::File;

/// Where the file ends, if it's cut short by what it says of its own length, whether or not
/// frames are missing.
pub fn ends_early<S: Source + ?Sized>(source: &S, file: &File<'_>, limits: &Limits) -> Option<u64> {
    match file {
        File::Mp4(movie) => movie.ends_early(source, limits),
        _ => cut_short(source, file, &Ok(()), limits),
    }
}

/// That reading every frame wanted of a file, without an error, gave all there were to be, for a
/// job whose output would pass for complete: [`Error::Truncated`] in a file cut short where only
/// what it says of its own length shows it.
pub fn whole<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    limits: &Limits,
) -> Result<(), Error> {
    match cut_short(source, file, &Ok(()), limits) {
        Some(at) => Err(Error::Truncated { at }),
        None => Ok(()),
    }
}

/// Where the file ends, if reading its frames `ended` as it does in a file cut short, as a
/// download that stopped or a recording that was interrupted: every whole frame has been given
/// then. A job that writes segments ends there too; one that writes a whole file fails, as its
/// file would pass for complete.
pub fn cut_short<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    ended: &Result<(), Error>,
    limits: &Limits,
) -> Option<u64> {
    match file {
        File::Matroska(mkv) => mkv.cut_short(source, ended),
        File::Mp4(movie) => movie.cut_short(source, ended, limits),
        File::Asf(asf) => asf.cut_short(source, ended),
        File::Avi(..) | File::Ts(_) | File::Ps(_) => None,
    }
}
