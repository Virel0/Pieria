//! What a ZIP archive is, by the names in its central directory (PKWARE's APPNOTE, 4.3): a
//! book, a comic, an Office document, a package, or an archive of anything. Nothing in it is
//! unpacked.

use pieria_core::{Error, Limits, Source};

use crate::kind::{Group, Kind, claimed};
use crate::part::read;
use crate::signature::le32;

/// The end record's length without its comment, which can be 65,535 bytes long.
const END: usize = 22;

/// The kind of ZIP archive in `source`, which starts with `head`.
pub(crate) fn kind<S: Source + ?Sized>(
    source: &S,
    head: &[u8],
    limits: &Limits,
) -> Result<Kind, Error> {
    // EPUB and OpenDocument put their type first, uncompressed, for readers like this one.
    let first = head.get(30..).unwrap_or_default();
    if first.starts_with(b"mimetypeapplication/epub+zip") {
        return Ok(Kind::Epub);
    }
    if first.starts_with(b"mimetypeapplication/vnd.oasis.opendocument") {
        return Ok(Kind::OfficeDocument);
    }
    let Some(directory) = directory(source, limits)? else {
        return Ok(Kind::Zip);
    };
    let mut names = Names::default();
    let mut rest = directory.as_slice();
    while let Some((name, after)) = entry(rest) {
        names.add(&String::from_utf8_lossy(name));
        rest = after;
    }
    Ok(names.kind())
}

/// The central directory, where the end record near the end of the file says it is; `None` for
/// an archive cut short, one too large for this record, or a directory past the limits.
fn directory<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Option<Vec<u8>>, Error> {
    let size = source.size().unwrap_or(0);
    let from = size.saturating_sub((END + 0xFFFF) as u64);
    let tail = read(source, from, END + 0xFFFF)?;
    let Some(at) = tail.windows(4).rposition(|w| w == b"PK\x05\x06") else {
        return Ok(None);
    };
    let field = |i: usize| le32(&tail, at.saturating_add(i)).map(u64::from);
    let (Some(len), Some(_)) = (field(12), field(16)) else {
        return Ok(None);
    };
    // It ends where the record starts, wherever an archive after other data says it is.
    let Some(start) = from.saturating_add(at as u64).checked_sub(len) else {
        return Ok(None);
    };
    match limits.allocation(len, start) {
        Ok(len) => read(source, start, len).map(Some),
        Err(_) => Ok(None),
    }
}

/// The name of the entry `data` starts with, and what follows the entry.
fn entry(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let fields = data.strip_prefix(b"PK\x01\x02")?.first_chunk::<42>()?;
    let word = |i: usize| {
        let bytes = fields.get(i..)?.first_chunk::<2>()?;
        Some(usize::from(u16::from_le_bytes(*bytes)))
    };
    let (name, extra, comment) = (word(24)?, word(26)?, word(28)?);
    let rest = data.get(46..)?;
    let after = rest.get(name.checked_add(extra)?.checked_add(comment)?..)?;
    Some((rest.get(..name)?, after))
}

/// What an archive's names say of it.
#[derive(Default)]
struct Names {
    named: Option<Kind>,
    pictures: u64,
    others: u64,
}

impl Names {
    fn add(&mut self, name: &str) {
        let kind = match name {
            "AndroidManifest.xml" => Some(Kind::AndroidPackage),
            "AppxManifest.xml" | "AppxMetadata/AppxBundleManifest.xml" => {
                Some(Kind::WindowsAppPackage)
            }
            "META-INF/MANIFEST.MF" => Some(Kind::JavaArchive),
            "[Content_Types].xml" => Some(Kind::OfficeDocument),
            _ => None,
        };
        // Packages carry a Java manifest or Office's list of types beside their own.
        let package = |k| matches!(k, Kind::AndroidPackage | Kind::WindowsAppPackage);
        if let Some(kind) = kind
            && !self.named.is_some_and(package)
        {
            self.named = Some(kind);
        }
        let file = name.rsplit('/').next().unwrap_or_default();
        // Folders, and what systems leave beside the files.
        if matches!(file, "" | "Thumbs.db" | ".DS_Store") || name.starts_with("__MACOSX/") {
            return;
        }
        let extension = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        match extension.as_deref().and_then(claimed) {
            Some(Group::Picture) => self.pictures = self.pictures.saturating_add(1),
            Some(Group::Text) => {}
            _ => self.others = self.others.saturating_add(1),
        }
    }

    fn kind(&self) -> Kind {
        match self.named {
            Some(kind) => kind,
            None if self.pictures > 0 && self.others == 0 => Kind::ComicArchive,
            None => Kind::Zip,
        }
    }
}

#[cfg(test)]
mod tests;
