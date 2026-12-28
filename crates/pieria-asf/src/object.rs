//! What an ASF file is made of: objects, each a 16-byte identifier, its whole size (these 24
//! bytes included) as a 64-bit little-endian number, and its content. The identifiers are those
//! in the files ffmpeg writes, named here by what was seen to be in the object
//! (`docs/observations/asf.md`).

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::fields::Fields;

/// An object's identifier, as the file stores it.
pub(crate) type Id = [u8; 16];

/// An identifier from its bytes in the file, read as one big-endian number.
const fn id(bytes: u128) -> Id {
    bytes.to_be_bytes()
}

/// The first object of every file, holding those that describe it.
pub(crate) const HEADER: Id = id(0x3026b275_8e66cf11_a6d900aa_0062ce6c);
/// The object after it, holding the data packets.
pub(crate) const DATA: Id = id(0x3626b275_8e66cf11_a6d900aa_0062ce6c);
/// The object after that, in files with video: which packet to seek to, second by second.
pub(crate) const INDEX: Id = id(0x90080033_b1e5cf11_89f400a0_c90349cb);

/// In the header: the file's sizes and times.
pub(crate) const FILE: Id = id(0xa1dcab8c_47a9cf11_8ee400c0_0c205365);
/// In the header: more objects.
pub(crate) const MORE: Id = id(0xb503bf5f_2ea9cf11_8ee300c0_0c205365);
/// In the header: the title, artist, copyright and description, by their place.
pub(crate) const TITLES: Id = id(0x3326b275_8e66cf11_a6d900aa_0062ce6c);
/// In the header: tags, by their name.
pub(crate) const TAGS: Id = id(0x40a4d0d2_07e3d211_97f000a0_c95ea850);
/// In the header: chapters.
pub(crate) const CHAPTERS: Id = id(0x01cd87f4_51a9cf11_8ee600c0_0c205365);
/// In the header: one stream.
pub(crate) const STREAM: Id = id(0x9107dcb7_b7a9cf11_8ee600c0_0c205365);
/// In the header: the codecs' names as text, which nothing here needs.
pub(crate) const CODEC_NAMES: Id = id(0x4052d186_1d31d011_a3a400a0_c90348f6);

/// Among the objects of [`MORE`]: the languages streams name by their place.
pub(crate) const LANGUAGES: Id = id(0xa946437c_e0effc4b_b229393e_de415c85);
/// Among them, in files with several audio streams: ffprobe answers the same whatever it holds.
pub(crate) const SEVERAL_SOUNDS: Id = id(0x405a46d1_795a3843_b71be36b_8fd6c249);
/// Among them: a stream's bit rate and language.
pub(crate) const STREAM_DETAILS: Id = id(0xcba5e614_72c63243_8399a969_52065b5a);
/// Among them: named values of a stream, such as its pixels' shape.
pub(crate) const STREAM_VALUES: Id = id(0xeacbf8c5_af5b7748_8467aa8c_44fa4cca);

/// In a stream's object: that it's video.
pub(crate) const VIDEO: Id = id(0xc0ef19bc_4d5bcf11_a8fd0080_5f5c442b);
/// In a stream's object: that it's audio.
pub(crate) const AUDIO: Id = id(0x409e69f8_4d5bcf11_a8fd0080_5f5c442b);
/// The second identifier in every audio stream's object.
pub(crate) const WITH_AUDIO: Id = id(0x50cdc3bf_8f61cf11_8bb200aa_00b4e220);
/// The second identifier in every video stream's.
pub(crate) const WITH_VIDEO: Id = id(0x0057fb20_555bcf11_a8fd0080_5f5c442b);

/// The size of an object's identifier and size.
pub(crate) const HEAD: u64 = 24;

/// An object's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Object {
    /// Its identifier.
    pub id: Id,
    /// Where it starts.
    pub at: u64,
    /// Its size, from there.
    pub size: u64,
}

impl Object {
    /// Where its content starts.
    pub(crate) fn content_at(&self) -> u64 {
        self.at.saturating_add(HEAD)
    }

    /// Where it ends.
    pub(crate) fn end(&self) -> u64 {
        self.at.saturating_add(self.size)
    }
}

/// The object that starts at `at`.
pub(crate) fn object<S: Source + ?Sized>(source: &S, at: u64) -> Result<Object, Error> {
    let mut head = [0; HEAD as usize];
    read_exact_at(source, at, &mut head)?;
    let mut f = Fields::new(&head, at);
    Ok(Object {
        id: f.array()?,
        at,
        size: f.u64()?,
    })
}

/// The content of `object`, read whole within `limits`.
pub(crate) fn content<S: Source + ?Sized>(
    source: &S,
    object: &Object,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let size = object.size.checked_sub(HEAD).ok_or(too_short(object.at))?;
    let mut data = vec![0; limits.allocation(size, object.at)?];
    read_exact_at(source, object.content_at(), &mut data)?;
    Ok(data)
}

/// Calls `each` with every object in `f`, which holds nothing else: its identifier, and its
/// content.
pub(crate) fn each_object<'a>(
    mut f: Fields<'a>,
    mut each: impl FnMut(Id, Fields<'a>) -> Result<(), Error>,
) -> Result<(), Error> {
    while !f.clone().rest().is_empty() {
        let at = f.position();
        let id = f.array()?;
        let size = f.u64()?.checked_sub(HEAD).ok_or(too_short(at))?;
        let content_at = f.position();
        let content = f.take(usize::try_from(size).unwrap_or(usize::MAX))?;
        each(id, Fields::new(content, content_at))?;
    }
    Ok(())
}

fn too_short(at: u64) -> Error {
    Error::Invalid {
        at,
        what: "an ASF object smaller than its own head",
    }
}
