//! Attachments (RFC 9559, section 5.1.6): files carried inside the file, such as subtitle
//! fonts. They're listed by walking their headers; a file's data is read only when asked for,
//! so fonts and pictures never sit in memory unasked.

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::ebml::{Header, as_u64, read_body, read_header, string, uint, utf8};
use crate::ids;

/// A file attached to a Matroska file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// Its unique ID.
    pub uid: u64,
    /// Its file name.
    pub name: String,
    /// Its media type, such as `font/ttf`.
    pub media_type: String,
    /// What it is, if the file says.
    pub description: Option<String>,
    /// How many bytes it holds.
    pub size: u64,
    /// Where its bytes start in the file.
    data_at: u64,
}

impl Attachment {
    /// Where its bytes start in the file.
    pub fn data_at(&self) -> u64 {
        self.data_at
    }
}

/// Reads `attachment`'s bytes from `source`, within `limits`.
pub fn read_attachment<S: Source + ?Sized>(
    source: &S,
    attachment: &Attachment,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    if let Some(total) = source.size()
        && attachment.data_at.saturating_add(attachment.size) > total
    {
        return Err(Error::Truncated { at: total });
    }
    let mut data = vec![0; limits.allocation(attachment.size, attachment.data_at)?];
    read_exact_at(source, attachment.data_at, &mut data)?;
    Ok(data)
}

/// The files listed in the Attachments element `header` heads.
pub(crate) fn list<S: Source + ?Sized>(
    source: &S,
    header: &Header,
    limits: &Limits,
) -> Result<Vec<Attachment>, Error> {
    let mut files = Vec::new();
    for child in walk(source, header, limits)? {
        if child.id == ids::ATTACHED_FILE {
            limits.elements(as_u64(files.len()).saturating_add(1), child.data_at)?;
            files.push(file(source, &child, limits)?);
        }
    }
    Ok(files)
}

fn file<S: Source + ?Sized>(
    source: &S,
    header: &Header,
    limits: &Limits,
) -> Result<Attachment, Error> {
    let (mut uid, mut name, mut media_type, mut description, mut data) =
        (0, None, None, None, None);
    for child in walk(source, header, limits)? {
        if child.id == ids::FILE_DATA {
            data = Some((child.data_at, child.size.unwrap_or(0)));
            continue;
        }
        if !matches!(
            child.id,
            ids::FILE_UID | ids::FILE_NAME | ids::FILE_MEDIA_TYPE | ids::FILE_DESCRIPTION
        ) {
            continue;
        }
        let (body, at) = (read_body(source, &child, limits)?, child.data_at);
        match child.id {
            ids::FILE_UID => uid = uint(&body, at)?,
            ids::FILE_NAME => name = Some(utf8(&body, at)?),
            ids::FILE_MEDIA_TYPE => media_type = Some(string(&body, at)?),
            _ => description = Some(utf8(&body, at)?),
        }
    }
    match (name, media_type, data) {
        (Some(name), Some(media_type), Some((data_at, size))) if uid != 0 => Ok(Attachment {
            uid,
            name,
            media_type,
            description,
            size,
            data_at,
        }),
        _ => Err(Error::Invalid {
            at: header.data_at,
            what: "an attachment without an ID, a name, a media type or its data",
        }),
    }
}

/// The headers of the elements inside `parent`, read one by one without reading their data.
fn walk<S: Source + ?Sized>(
    source: &S,
    parent: &Header,
    limits: &Limits,
) -> Result<Vec<Header>, Error> {
    let end = parent.end().ok_or(Error::Invalid {
        at: parent.data_at,
        what: "an attachment list of unknown size",
    })?;
    let mut headers = Vec::new();
    let mut at = parent.data_at;
    while at < end {
        limits.elements(as_u64(headers.len()).saturating_add(1), at)?;
        let header = read_header(source, at)?;
        let next = header
            .end()
            .filter(|&next| next <= end)
            .ok_or(Error::Invalid {
                at,
                what: "an element running past the end of its parent",
            })?;
        headers.push(header);
        at = next;
    }
    Ok(headers)
}

#[cfg(test)]
mod tests;
