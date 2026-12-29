//! The header object: the file's times and packet size, its streams, tags and chapters, each in an
//! object of its own (`docs/observations/asf.md`). An object of any other kind is passed over by its
//! size, as ffprobe passes over it. A stream of another kind than video or audio is refused, and so
//! is one whose number has bits above its low 7 set: ffmpeg never sets them, and what they'd say of
//! its data isn't known.

use pieria_avi::{BitmapInfo, WaveFormat, bitmap_info, wave_format};
use pieria_core::{Error, Limits};

use crate::fields::Fields;
use crate::frames::Spread;
use crate::object::{
    AUDIO, CHAPTERS, FILE, LANGUAGES, MORE, STREAM, STREAM_DETAILS, STREAM_VALUES, TAGS, TITLES,
    VIDEO, each_object,
};

/// The most streams a file can number: a payload gives a stream's number 7 bits.
const MAX_NUMBER: u16 = 127;

/// The value type of text among the tags, and of a 32-bit number among a stream's values.
const TEXT: u16 = 0;
const NUMBER: u16 = 3;

/// The file's sizes and times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileInfo {
    /// The file's size, as its writer left it: 0 where it couldn't go back to write it.
    pub size: u64,
    /// How long the file plays, in units of 100 ns, [`FileInfo::preroll_ms`] included.
    pub play_time: u64,
    /// What every time in the file is ahead by, in milliseconds.
    pub preroll_ms: u32,
    /// Whether the size and play time were never written, as in a file written to a pipe.
    pub unfinished: bool,
    /// The size of a data packet that doesn't say its own, and the most one that does can say.
    pub packet_size: u32,
    /// The least a data packet takes, what follows a smaller one up to it unused: the same as
    /// [`FileInfo::packet_size`] in a file whose packets all have one size.
    pub least_packet_size: u32,
}

impl FileInfo {
    /// How long the file plays, in milliseconds, in a source of `size` bytes. None where the
    /// header doesn't say, or where the size it gives is off by a twentieth of the smaller or
    /// more, as for a file cut short: ffprobe gives none there either.
    pub fn duration_ms(&self, size: Option<u64>) -> Option<u64> {
        let sound = self.size == 0
            || size.is_none_or(|size| size.abs_diff(self.size) < size.min(self.size) / 20);
        if self.unfinished || !sound {
            return None;
        }
        (self.play_time / 10_000)
            .checked_sub(u64::from(self.preroll_ms))
            .filter(|&ms| ms > 0)
    }
}

/// A stream's format, by its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Format {
    /// Video: a `BITMAPINFOHEADER`, as AVI's streams have.
    Video(BitmapInfo),
    /// Audio: a `WAVEFORMATEX`, likewise.
    Audio(WaveFormat),
}

/// One stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// Its number, 1 to 127, by which data packets name it.
    pub number: u8,
    /// Its format.
    pub format: Format,
    /// Its language, as the file gives it (`en`, `fr`), if it does.
    pub language: Option<String>,
    /// Its bit rate in bits per second, if the file gives one beside its format.
    pub bit_rate: Option<u32>,
    /// The shape of each of its pixels, width to height, if the file says.
    pub pixel_aspect: Option<(u32, u32)>,
    /// How its frames' bytes are stored, for audio whose aren't in their order.
    pub(crate) spread: Option<Spread>,
}

/// One chapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    /// When it starts, in units of 100 ns from the file's start.
    pub start: u64,
    /// Its title.
    pub title: String,
}

/// What the header holds.
#[derive(Debug, Default)]
pub(crate) struct Header {
    pub file: Option<FileInfo>,
    pub streams: Vec<Stream>,
    pub tags: Vec<(String, String)>,
    pub chapters: Vec<Chapter>,
    languages: Vec<String>,
    details: Vec<Details>,
    aspects: Vec<(u16, Side, u32)>,
}

/// A stream's bit rate and the place of its language among the file's.
#[derive(Debug)]
struct Details {
    number: u16,
    bit_rate: u32,
    language: u16,
}

/// Which side of a pixel a value gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Width,
    Height,
}

/// Reads the header object's content, `bytes`, which starts at byte `at`.
pub(crate) fn parse(bytes: &[u8], at: u64, limits: &Limits) -> Result<Header, Error> {
    let mut h = Header::default();
    let mut f = Fields::new(bytes, at);
    // The number of objects, and two bytes the same in every file.
    f.take(6)?;
    each_object(f, |id, mut f| match id {
        FILE => {
            h.file = Some(file(f)?);
            Ok(())
        }
        MORE => {
            // An identifier, a number and the size of the objects, the same but for the size.
            f.take(22)?;
            each_object(f, |id, f| h.more(id, f, limits))
        }
        TITLES => h.titles(f),
        TAGS => h.tags(f, limits),
        CHAPTERS => h.chapters(f, limits),
        STREAM => h.stream(f),
        _ => Ok(()),
    })?;
    h.settle();
    Ok(h)
}

fn unseen(at: u64, what: &'static str) -> Error {
    Error::Unsupported { at, what }
}

/// A size as a number of bytes to take, more than there are where it doesn't fit.
fn sized(size: u32) -> usize {
    usize::try_from(size).unwrap_or(usize::MAX)
}

fn file(mut f: Fields<'_>) -> Result<FileInfo, Error> {
    let at = f.position();
    f.take(16)?;
    let size = f.u64()?;
    // When the file was made, and how many data packets it has.
    f.take(16)?;
    let play_time = f.u64()?;
    // Another time, which ffprobe answers the same without.
    f.take(8)?;
    let preroll = f.u64()?;
    let flags = f.u32()?;
    let (least, most) = (f.u32()?, f.u32()?);
    if most == 0 || least > most {
        return Err(Error::Invalid {
            at,
            what: "ASF data packets of no size, or whose least size is over the most",
        });
    }
    Ok(FileInfo {
        size,
        play_time,
        preroll_ms: u32::try_from(preroll).map_err(|_| Error::Invalid {
            at,
            what: "an ASF preroll past 32 bits of milliseconds",
        })?,
        unfinished: flags & 1 != 0,
        packet_size: most,
        least_packet_size: least,
    })
}

impl Header {
    /// Reads an object that [`MORE`] holds.
    fn more(&mut self, id: crate::object::Id, f: Fields<'_>, limits: &Limits) -> Result<(), Error> {
        match id {
            LANGUAGES => self.languages(f),
            STREAM_DETAILS => self.details(f),
            STREAM_VALUES => self.values(f, limits),
            _ => Ok(()),
        }
    }

    fn languages(&mut self, mut f: Fields<'_>) -> Result<(), Error> {
        for _ in 0..f.u16()? {
            let size = f.u8()?;
            self.languages.push(f.text(size.into())?);
        }
        Ok(())
    }

    /// A stream's bit rate and language, then two lists passed over and objects, among which the
    /// stream's own can be.
    fn details(&mut self, mut f: Fields<'_>) -> Result<(), Error> {
        f.take(16)?;
        let bit_rate = f.u32()?;
        f.take(28)?;
        let (number, language) = (f.u16()?, f.u16()?);
        f.take(8)?;
        let (first, second) = (f.u16()?, f.u16()?);
        for _ in 0..first {
            f.take(2)?;
            let size = f.u16()?;
            f.take(size.into())?;
        }
        for _ in 0..second {
            f.take(18)?;
            let size = f.u32()?;
            f.take(sized(size))?;
        }
        self.details.push(Details {
            number,
            bit_rate,
            language,
        });
        each_object(f, |id, f| match id {
            STREAM => self.stream(f),
            _ => Ok(()),
        })
    }

    /// A stream's named values, of which its pixels' shape is taken.
    fn values(&mut self, mut f: Fields<'_>, limits: &Limits) -> Result<(), Error> {
        for n in 0..f.u16()? {
            limits.elements(u64::from(n) + 1, f.position())?;
            f.take(2)?;
            let number = f.u16()?;
            let (name, kind, size) = (f.u16()?, f.u16()?, f.u32()?);
            let name = f.text(name.into())?;
            let mut value = Fields::new(f.take(sized(size))?, f.position());
            let side = match name.as_str() {
                "AspectRatioX" => Side::Width,
                "AspectRatioY" => Side::Height,
                _ => continue,
            };
            if kind == NUMBER {
                self.aspects.push((number, side, value.u32()?));
            }
        }
        Ok(())
    }

    /// The tags told by their place: the title, artist, copyright and comment, then a fifth, which
    /// ffprobe doesn't give.
    fn titles(&mut self, mut f: Fields<'_>) -> Result<(), Error> {
        let mut sizes = [0; 5];
        for size in &mut sizes {
            *size = f.u16()?;
        }
        for (name, size) in ["title", "artist", "copyright", "comment"]
            .into_iter()
            .zip(sizes)
        {
            let value = f.text(size.into())?;
            self.tag(name.to_owned(), value);
        }
        Ok(())
    }

    fn tags(&mut self, mut f: Fields<'_>, limits: &Limits) -> Result<(), Error> {
        for n in 0..f.u16()? {
            limits.elements(u64::from(n) + 1, f.position())?;
            let size = f.u16()?;
            let name = f.text(size.into())?;
            let (kind, size) = (f.u16()?, f.u16()?);
            let value = f.text(size.into())?;
            // Only text was seen; what else a value may be isn't guessed at.
            if kind == TEXT {
                self.tag(name, value);
            }
        }
        Ok(())
    }

    fn tag(&mut self, name: String, value: String) {
        if !value.is_empty() {
            self.tags.push((name, value));
        }
    }

    fn chapters(&mut self, mut f: Fields<'_>, limits: &Limits) -> Result<(), Error> {
        f.take(16)?;
        let count = f.u32()?;
        // Two bytes and a text, by its size, neither of which ffprobe gives.
        f.take(2)?;
        let size = f.u16()?;
        f.take(size.into())?;
        for n in 0..count {
            limits.elements(u64::from(n) + 1, f.position())?;
            // ffprobe answers the same whatever these and the ten bytes after the time hold.
            f.take(8)?;
            let start = f.u64()?;
            f.take(10)?;
            let characters = sized(f.u32()?);
            let title = f.text(characters.saturating_mul(2))?;
            self.chapters.push(Chapter { start, title });
        }
        Ok(())
    }

    fn stream(&mut self, mut f: Fields<'_>) -> Result<(), Error> {
        let at = f.position();
        let kind = f.array()?;
        // A second identifier, and 8 bytes: ffprobe answers the same without them.
        f.take(24)?;
        let (setup, after) = (f.u32()?, f.u32()?);
        let number = f.u16()?;
        f.take(4)?;
        let mut setup = Fields::new(f.take(sized(setup))?, f.position());
        let mut after = Fields::new(f.take(sized(after))?, f.position());
        if number == 0 || number > MAX_NUMBER {
            return Err(unseen(at, "an ASF stream whose number isn't 1 to 127"));
        }
        let number = u8::try_from(number).unwrap_or(0);
        if self.streams.iter().any(|s| s.number == number) {
            return Err(Error::Invalid {
                at,
                what: "two ASF streams of the same number",
            });
        }
        let mut spread = None;
        let format = match kind {
            VIDEO => {
                // The size again, a number that's always 2, and the size of what follows.
                setup.take(11)?;
                let at = setup.position();
                let size = setup.clone().u32()?;
                let bytes = setup.rest();
                // The structure gives its own size, setup data included.
                let bytes = bytes.get(..sized(size)).unwrap_or(bytes);
                Format::Video(bitmap_info(bytes, at)?)
            }
            AUDIO => {
                let stored = Spread {
                    rows: after.u8()?,
                    row: after.u16()?,
                    piece: after.u16()?,
                };
                // One row, as ffmpeg writes, is in its order.
                spread = Some(stored).filter(|s| s.rows > 1);
                let at = setup.position();
                Format::Audio(wave_format(setup.rest(), at)?)
            }
            _ => return Err(unseen(at, "an ASF stream of a kind not seen")),
        };
        self.streams.push(Stream {
            number,
            format,
            language: None,
            bit_rate: None,
            pixel_aspect: None,
            spread,
        });
        Ok(())
    }

    /// Gives each stream what other objects say of it, by its number, and counts the chapters'
    /// times from the file's start.
    fn settle(&mut self) {
        for s in &mut self.streams {
            let number = u16::from(s.number);
            if let Some(d) = self.details.iter().rfind(|d| d.number == number) {
                s.bit_rate = Some(d.bit_rate).filter(|&b| b > 0);
                let language = self.languages.get(usize::from(d.language));
                s.language = language.filter(|l| !l.is_empty()).cloned();
            }
            let side = |side: Side| {
                let of = |a: &&(u16, Side, u32)| a.0 == number && a.1 == side;
                self.aspects.iter().rfind(of).map(|a| a.2)
            };
            s.pixel_aspect = side(Side::Width)
                .zip(side(Side::Height))
                .filter(|&(x, y)| x > 0 && y > 0);
        }
        let preroll = self.file.map_or(0, |f| u64::from(f.preroll_ms) * 10_000);
        for c in &mut self.chapters {
            c.start = c.start.saturating_sub(preroll);
        }
    }
}

#[cfg(test)]
mod tests;
